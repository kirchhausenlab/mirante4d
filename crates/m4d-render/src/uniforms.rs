use crate::camera::{CameraView, SlicePlane};
use crate::lut::srgb_to_linear;
use crate::params::{
    ClipBounds, Filtering, FoveationParams, HoverAid, OverlayLine, VolumeRenderParams, finite_or,
};
use bytemuck::{Pod, Zeroable};
use glam::DVec3;
use m4d_format::{Manifest, dataset_physical_extent};

pub const MAX_LOD_LEVELS: usize = 12;

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct SliceUniforms {
    pub origin_voxel_frac: [f32; 4],
    pub origin_voxel_int: [i32; 4],
    pub u_voxel_step: [f32; 4],
    pub v_voxel_step: [f32; 4],
    pub dataset_dims: [u32; 4],
    pub page_slots: [u32; 4],
    pub page_texels: [u32; 4],
    pub bg_linear: [f32; 4],
    pub meta: [u32; 4],
    pub meta2: [u32; 4],
    pub scale_factors: [f32; 4],
    pub level_scales: [[u32; 4]; MAX_LOD_LEVELS],
}

pub(crate) struct SliceUniformInput<'a> {
    pub manifest: &'a Manifest,
    pub plane: &'a SlicePlane,
    pub lod: u32,
    pub channel_count: u32,
    pub page_mask: u32,
    pub page_max_probes: u32,
    pub filtering: Filtering,
    pub page_slots: [u32; 3],
    pub page_texels: [u32; 3],
    pub bg_srgb: [f32; 3],
}

impl SliceUniforms {
    pub(crate) fn build(input: &SliceUniformInput<'_>) -> Self {
        let SliceUniformInput {
            manifest,
            plane,
            lod,
            channel_count,
            page_mask,
            page_max_probes,
            filtering,
            page_slots,
            page_texels,
            bg_srgb,
        } = *input;
        let spacing = manifest.effective_spacing_micrometers();
        let origin_v = DVec3::new(
            plane.origin_world.x / spacing[0],
            plane.origin_world.y / spacing[1],
            plane.origin_world.z / spacing[2],
        );
        let origin_floor = origin_v.floor();
        let origin_frac = (origin_v - origin_floor).as_vec3();
        let u_step = DVec3::new(
            plane.u_axis.x / spacing[0],
            plane.u_axis.y / spacing[1],
            plane.u_axis.z / spacing[2],
        )
        .as_vec3();
        let v_step = DVec3::new(
            plane.v_axis.x / spacing[0],
            plane.v_axis.y / spacing[1],
            plane.v_axis.z / spacing[2],
        )
        .as_vec3();
        let level_count = manifest.levels.len().min(MAX_LOD_LEVELS);
        let mut level_scales = [[1u32, 1, 1, 0]; MAX_LOD_LEVELS];
        for (i, lvl) in manifest.levels.iter().take(level_count).enumerate() {
            level_scales[i] = [lvl.scale_xyz[0], lvl.scale_xyz[1], lvl.scale_xyz[2], 0];
        }
        let max_val_inv = 1.0 / f32::from(manifest.intensity_type.max_value());
        Self {
            origin_voxel_frac: [origin_frac.x, origin_frac.y, origin_frac.z, 0.0],
            origin_voxel_int: [
                origin_floor.x as i32,
                origin_floor.y as i32,
                origin_floor.z as i32,
                0,
            ],
            u_voxel_step: [u_step.x, u_step.y, u_step.z, 0.0],
            v_voxel_step: [v_step.x, v_step.y, v_step.z, 0.0],
            dataset_dims: [
                manifest.dimensions_xyz[0],
                manifest.dimensions_xyz[1],
                manifest.dimensions_xyz[2],
                0,
            ],
            page_slots: [page_slots[0], page_slots[1], page_slots[2], 0],
            page_texels: [page_texels[0], page_texels[1], page_texels[2], 0],
            bg_linear: [
                srgb_to_linear(bg_srgb[0]),
                srgb_to_linear(bg_srgb[1]),
                srgb_to_linear(bg_srgb[2]),
                1.0,
            ],
            meta: [
                lod.min(level_count.saturating_sub(1) as u32),
                channel_count,
                page_mask,
                u32::from(filtering == Filtering::Trilinear),
            ],
            meta2: [level_count as u32, page_max_probes.max(1), 0, 0],
            scale_factors: [
                plane.half_extent_uv[0] as f32,
                plane.half_extent_uv[1] as f32,
                max_val_inv,
                0.0,
            ],
            level_scales,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct VolumeUniforms {
    pub inv_view_proj: [[f32; 4]; 4],
    pub eye_level_voxel_int: [i32; 4],
    pub eye_level_voxel_frac: [f32; 4],
    pub clip_min_rel: [f32; 4],
    pub clip_max_rel: [f32; 4],
    pub inv_level_spacing: [f32; 4],
    pub level_dims: [u32; 4],
    pub page_slots: [u32; 4],
    pub page_texels: [u32; 4],
    pub bg_linear: [f32; 4],
    pub light_dir: [f32; 4],
    pub light_params: [f32; 4],
    pub ray_params: [f32; 4],
    pub meta: [u32; 4],
    pub meta2: [u32; 4],
    pub scalar_dir_dims: [u32; 4],
    pub scalar_dir_origin: [u32; 4],
    pub label_dir_dims: [u32; 4],
    pub foveation_params: [f32; 4],
    pub clip_plane_rel: [f32; 4],
    pub level_rel_scale: [[u32; 4]; MAX_LOD_LEVELS],
}

pub(crate) struct VolumeUniformInput<'a> {
    pub manifest: &'a Manifest,
    pub view: &'a CameraView,
    pub lod: u32,
    pub channel_count: u32,
    pub page_mask: u32,
    pub page_max_probes: u32,
    pub page_slots: [u32; 3],
    pub page_texels: [u32; 3],
    pub scalar_dir_dims: [u32; 4],
    pub scalar_dir_origin: [u32; 4],
    pub label_dir_dims: [u32; 4],
    pub params: &'a VolumeRenderParams,
}

impl VolumeUniforms {
    pub(crate) fn build(input: &VolumeUniformInput<'_>) -> Self {
        let VolumeUniformInput {
            manifest,
            view,
            lod,
            channel_count,
            page_mask,
            page_max_probes,
            page_slots,
            page_texels,
            scalar_dir_dims,
            scalar_dir_origin,
            label_dir_dims,
            params,
        } = *input;
        let level_count = manifest.levels.len().min(MAX_LOD_LEVELS);
        let safe_lod = (lod as usize).min(level_count.saturating_sub(1));
        let ls = manifest.level_spacing_micrometers(safe_lod);
        let eye_v = DVec3::new(
            view.eye_world.x / ls[0],
            view.eye_world.y / ls[1],
            view.eye_world.z / ls[2],
        );
        let eye_floor = eye_v.floor();
        let eye_frac = (eye_v - eye_floor).as_vec3();

        let extent = dataset_physical_extent(manifest);
        let clip = params.clip.clamped();
        let clip_min = DVec3::new(
            extent.x * clip.min_norm[0],
            extent.y * clip.min_norm[1],
            extent.z * clip.min_norm[2],
        ) - view.eye_world;
        let clip_max = DVec3::new(
            extent.x * clip.max_norm[0],
            extent.y * clip.max_norm[1],
            extent.z * clip.max_norm[2],
        ) - view.eye_world;

        let raw_light = if let Some(wdir) = params.lighting.world_direction_override {
            DVec3::new(f64::from(wdir[0]), f64::from(wdir[1]), f64::from(wdir[2]))
        } else if params.lighting.tied_to_camera {
            -view.forward()
        } else {
            DVec3::new(
                f64::from(params.lighting.direction_view[0]),
                f64::from(params.lighting.direction_view[1]),
                f64::from(params.lighting.direction_view[2]),
            )
        };
        let light_world = if raw_light.is_finite() && raw_light.length_squared() > 1e-12 {
            raw_light.normalize().as_vec3()
        } else {
            glam::Vec3::new(0.35, 0.55, 0.76).normalize()
        };

        let level = &manifest.levels[safe_lod];
        let base_scale = level.scale_xyz;
        let mut level_rel_scale = [[1u32, 1, 1, 0]; MAX_LOD_LEVELS];
        for (i, lvl) in manifest.levels.iter().take(level_count).enumerate() {
            if i >= safe_lod {
                level_rel_scale[i] = [
                    (lvl.scale_xyz[0] / base_scale[0].max(1)).max(1),
                    (lvl.scale_xyz[1] / base_scale[1].max(1)).max(1),
                    (lvl.scale_xyz[2] / base_scale[2].max(1)).max(1),
                    0,
                ];
            }
        }
        let max_val_inv = 1.0 / f32::from(manifest.intensity_type.max_value());

        Self {
            inv_view_proj: view.camera_relative_inv_view_proj().to_cols_array_2d(),
            eye_level_voxel_int: [
                eye_floor.x as i32,
                eye_floor.y as i32,
                eye_floor.z as i32,
                0,
            ],
            eye_level_voxel_frac: [eye_frac.x, eye_frac.y, eye_frac.z, 0.0],
            clip_min_rel: [clip_min.x as f32, clip_min.y as f32, clip_min.z as f32, 0.0],
            clip_max_rel: [clip_max.x as f32, clip_max.y as f32, clip_max.z as f32, 0.0],
            inv_level_spacing: [
                (1.0 / ls[0]) as f32,
                (1.0 / ls[1]) as f32,
                (1.0 / ls[2]) as f32,
                0.0,
            ],
            level_dims: [
                level.dimensions_xyz[0],
                level.dimensions_xyz[1],
                level.dimensions_xyz[2],
                0,
            ],
            page_slots: [page_slots[0], page_slots[1], page_slots[2], 0],
            page_texels: [page_texels[0], page_texels[1], page_texels[2], 0],
            bg_linear: [
                srgb_to_linear(params.background_srgb[0]),
                srgb_to_linear(params.background_srgb[1]),
                srgb_to_linear(params.background_srgb[2]),
                1.0,
            ],
            light_dir: [light_world.x, light_world.y, light_world.z, 0.0],
            light_params: [
                finite_or(params.lighting.ambient, 0.0).max(0.0),
                finite_or(params.lighting.diffuse, 0.75).max(0.0),
                finite_or(params.lighting.specular, 0.25).max(0.0),
                0.0,
            ],
            ray_params: [
                finite_or(params.samples_per_voxel, 1.0).max(0.125),
                0.0,
                max_val_inv,
                finite_or(params.jitter_strength, 0.0).max(0.0),
            ],
            meta: [
                safe_lod as u32,
                channel_count,
                page_mask,
                u32::from(params.filtering == Filtering::Trilinear),
            ],
            meta2: [
                params.max_steps.max(16),
                params.jitter_mode.as_u32(),
                level_count as u32,
                page_max_probes.max(1),
            ],
            scalar_dir_dims,
            scalar_dir_origin,
            label_dir_dims,
            foveation_params: [
                finite_or(params.foveation.strength, 0.0).max(0.0),
                finite_or(params.foveation.center_ndc[0], 0.0),
                finite_or(params.foveation.center_ndc[1], 0.0),
                if params.passthrough_alpha { 1.0 } else { 0.0 },
            ],
            clip_plane_rel: if let Some(p) = params.clip_plane {
                let n = DVec3::new(p[0], p[1], p[2]);
                let nlen = n.length();
                if n.is_finite() && p[3].is_finite() && nlen > 1e-9 {
                    let nn = n / nlen;
                    let d_norm = p[3] / nlen;
                    let d_rel = d_norm + nn.dot(view.eye_world);
                    [nn.x as f32, nn.y as f32, nn.z as f32, d_rel as f32]
                } else {
                    [0.0; 4]
                }
            } else {
                [0.0; 4]
            },
            level_rel_scale,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct GeomUniforms {
    pub view_proj: [[f32; 4]; 4],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct LineVertex {
    pub pos: [f32; 3],
    pub color: [f32; 3],
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct SlicePlane3dUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub origin_rel: [f32; 4],
    pub u_extent: [f32; 4],
    pub v_extent: [f32; 4],
    pub light_factor: [f32; 4],
    pub box_min_rel: [f32; 4],
    pub box_max_rel: [f32; 4],
}

impl SlicePlane3dUniforms {
    pub fn build(
        manifest: &Manifest,
        view: &CameraView,
        plane: &SlicePlane,
        clip: &ClipBounds,
    ) -> Self {
        let origin_rel = (plane.origin_world - view.eye_world).as_vec3();
        let u_ext = (plane.u_axis * plane.half_extent_uv[0]).as_vec3();
        let v_ext = (plane.v_axis * plane.half_extent_uv[1]).as_vec3();
        let normal = plane.u_axis.cross(plane.v_axis).normalize_or_zero();
        let facing = normal.dot(view.forward()).abs() as f32;
        let lf = 0.2 + 0.8 * facing;
        let extent = dataset_physical_extent(manifest);
        let clip = clip.clamped();
        let bmin = (DVec3::new(
            extent.x * clip.min_norm[0],
            extent.y * clip.min_norm[1],
            extent.z * clip.min_norm[2],
        ) - view.eye_world)
            .as_vec3();
        let bmax = (DVec3::new(
            extent.x * clip.max_norm[0],
            extent.y * clip.max_norm[1],
            extent.z * clip.max_norm[2],
        ) - view.eye_world)
            .as_vec3();
        Self {
            view_proj: view.camera_relative_view_proj().to_cols_array_2d(),
            origin_rel: [origin_rel.x, origin_rel.y, origin_rel.z, 1.0],
            u_extent: [u_ext.x, u_ext.y, u_ext.z, 0.0],
            v_extent: [v_ext.x, v_ext.y, v_ext.z, 0.0],
            light_factor: [lf, 0.0, 0.0, 0.0],
            box_min_rel: [bmin.x, bmin.y, bmin.z, 0.0],
            box_max_rel: [bmax.x, bmax.y, bmax.z, 0.0],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct HoverUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub center_rel: [f32; 4],
    pub right_vec: [f32; 4],
    pub up_vec: [f32; 4],
    pub color_linear: [f32; 4],
    pub foveation_params: [f32; 4],
}

impl HoverUniforms {
    pub fn build(view: &CameraView, hover: &HoverAid, foveation: FoveationParams) -> Self {
        let rel = (hover.world_pos - view.eye_world).as_vec3();
        let (right, up, is_disc) = if let Some(n) = hover.tangent_normal {
            let nn = n.normalize_or_zero();
            let seed = if nn.z.abs() < 0.9 { DVec3::Z } else { DVec3::X };
            let r = nn.cross(seed).normalize_or_zero().as_vec3();
            let u = nn.as_vec3().cross(r).normalize_or_zero();
            (r, u, 1.0f32)
        } else {
            (view.right().as_vec3(), view.up().as_vec3(), 0.0f32)
        };
        let radius = if hover.radius_world.is_finite() {
            hover.radius_world.max(1e-4) as f32
        } else {
            1e-4
        };
        Self {
            view_proj: view.camera_relative_view_proj().to_cols_array_2d(),
            center_rel: [rel.x, rel.y, rel.z, radius],
            right_vec: [right.x, right.y, right.z, 0.0],
            up_vec: [up.x, up.y, up.z, 0.0],
            color_linear: [
                srgb_to_linear(hover.color_srgb[0]),
                srgb_to_linear(hover.color_srgb[1]),
                srgb_to_linear(hover.color_srgb[2]),
                is_disc,
            ],
            foveation_params: [
                finite_or(foveation.strength, 0.0).max(0.0),
                finite_or(foveation.center_ndc[0], 0.0),
                finite_or(foveation.center_ndc[1], 0.0),
                0.0,
            ],
        }
    }
}

pub fn build_scene_line_vertices(
    manifest: &Manifest,
    view: &CameraView,
    params: &VolumeRenderParams,
    extra_lines: &[OverlayLine],
) -> Vec<LineVertex> {
    let mut verts = Vec::with_capacity(96 + extra_lines.len() * 2);
    let extent = dataset_physical_extent(manifest);
    let push_seg = |verts: &mut Vec<LineVertex>, a: DVec3, b: DVec3, srgb: [f32; 3]| {
        let color = [
            srgb_to_linear(srgb[0]),
            srgb_to_linear(srgb[1]),
            srgb_to_linear(srgb[2]),
        ];
        let ar = (a - view.eye_world).as_vec3();
        let br = (b - view.eye_world).as_vec3();
        verts.push(LineVertex {
            pos: [ar.x, ar.y, ar.z],
            color,
        });
        verts.push(LineVertex {
            pos: [br.x, br.y, br.z],
            color,
        });
    };

    const EDGES: [(usize, usize); 12] = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let box_corners = |bmin: DVec3, bmax: DVec3| -> [DVec3; 8] {
        [
            DVec3::new(bmin.x, bmin.y, bmin.z),
            DVec3::new(bmax.x, bmin.y, bmin.z),
            DVec3::new(bmax.x, bmax.y, bmin.z),
            DVec3::new(bmin.x, bmax.y, bmin.z),
            DVec3::new(bmin.x, bmin.y, bmax.z),
            DVec3::new(bmax.x, bmin.y, bmax.z),
            DVec3::new(bmax.x, bmax.y, bmax.z),
            DVec3::new(bmin.x, bmax.y, bmax.z),
        ]
    };

    if params.show_bounding_box {
        let corners = box_corners(DVec3::ZERO, extent);
        for (i, j) in EDGES {
            push_seg(&mut verts, corners[i], corners[j], [1.0, 1.0, 0.0]);
        }
    }

    if params.show_clipping_box {
        let clip = params.clip.clamped();
        let cmin = DVec3::new(
            extent.x * clip.min_norm[0],
            extent.y * clip.min_norm[1],
            extent.z * clip.min_norm[2],
        );
        let cmax = DVec3::new(
            extent.x * clip.max_norm[0],
            extent.y * clip.max_norm[1],
            extent.z * clip.max_norm[2],
        );
        let corners = box_corners(cmin, cmax);
        for (i, j) in EDGES {
            push_seg(&mut verts, corners[i], corners[j], [1.0, 0.0, 0.0]);
        }
    }

    if let Some(fb) = params.focus_box {
        let fb = fb.clamped();
        let fmin = DVec3::new(
            extent.x * fb.min_norm[0],
            extent.y * fb.min_norm[1],
            extent.z * fb.min_norm[2],
        );
        let fmax = DVec3::new(
            extent.x * fb.max_norm[0],
            extent.y * fb.max_norm[1],
            extent.z * fb.max_norm[2],
        );
        let corners = box_corners(fmin, fmax);
        for (i, j) in EDGES {
            push_seg(&mut verts, corners[i], corners[j], [0.15, 0.90, 1.0]);
        }
    }

    if params.show_axes {
        let axis_len = extent.min_element().max(1.0) * 0.25;
        let o = params.axes_origin_world.unwrap_or(extent * 0.5);
        let rot =
            if params.axes_rotation.is_finite() && params.axes_rotation.length_squared() > 1e-12 {
                params.axes_rotation.normalize()
            } else {
                glam::DQuat::IDENTITY
            };
        push_seg(
            &mut verts,
            o,
            o + (rot * DVec3::X) * axis_len,
            [1.0, 0.0, 0.0],
        );
        push_seg(
            &mut verts,
            o,
            o + (rot * DVec3::Y) * axis_len,
            [0.0, 1.0, 0.0],
        );
        push_seg(
            &mut verts,
            o,
            o + (rot * DVec3::Z) * axis_len,
            [0.0, 0.0, 1.0],
        );
    }

    for line in extra_lines {
        push_seg(
            &mut verts,
            line.start_world,
            line.end_world,
            line.color_srgb,
        );
    }
    verts
}
