use crate::camera::CameraView;
use crate::lut::srgb_to_linear;
use bytemuck::{Pod, Zeroable};
use glam::DVec3;

#[derive(Debug, Clone, Copy)]
pub struct TrackSphereInstance {
    pub center_world: DVec3,
    pub radius_world: f32,
    pub color_srgb: [f32; 3],
    pub pick_id: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct TrackSphereGpu {
    pub center_rel_radius: [f32; 4],
    pub color_linear_pick: [f32; 4],
}

impl TrackSphereGpu {
    pub fn from_instance(view: &CameraView, inst: &TrackSphereInstance) -> Self {
        let rel = (inst.center_world - view.eye_world).as_vec3();
        let radius = if inst.radius_world.is_finite() {
            inst.radius_world.max(1e-4)
        } else {
            1e-4
        };
        Self {
            center_rel_radius: [rel.x, rel.y, rel.z, radius],
            color_linear_pick: [
                srgb_to_linear(inst.color_srgb[0]),
                srgb_to_linear(inst.color_srgb[1]),
                srgb_to_linear(inst.color_srgb[2]),
                f32::from_bits(inst.pick_id),
            ],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct TrackSphereUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub right_vec: [f32; 4],
    pub up_vec: [f32; 4],
    pub forward_vec: [f32; 4],
}

impl TrackSphereUniforms {
    pub fn build(view: &CameraView) -> Self {
        let r = view.right().as_vec3();
        let u = view.up().as_vec3();
        let f = view.forward().as_vec3();
        Self {
            view_proj: view.camera_relative_view_proj().to_cols_array_2d(),
            right_vec: [r.x, r.y, r.z, 0.0],
            up_vec: [u.x, u.y, u.z, 0.0],
            forward_vec: [f.x, f.y, f.z, 0.0],
        }
    }
}

pub fn track_sphere_shader_source() -> &'static str {
    r#"
struct TrackUniforms {
    view_proj: mat4x4<f32>,
    right_vec: vec4<f32>,
    up_vec: vec4<f32>,
    forward_vec: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: TrackUniforms;

struct InstIn {
    @location(0) center_rel_radius: vec4<f32>,
    @location(1) color_linear_pick: vec4<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) quad_uv: vec2<f32>,
    @location(1) color_linear: vec3<f32>,
    @location(2) center_rel: vec3<f32>,
    @location(3) radius: f32,
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32, inst: InstIn) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    let q = corners[idx];
    let r = inst.center_rel_radius.w;
    let world_rel = inst.center_rel_radius.xyz
        + (u.right_vec.xyz * q.x + u.up_vec.xyz * q.y) * r;
    var out: VsOut;
    out.clip_pos = u.view_proj * vec4<f32>(world_rel, 1.0);
    out.quad_uv = q;
    out.color_linear = inst.color_linear_pick.rgb;
    out.center_rel = inst.center_rel_radius.xyz;
    out.radius = r;
    return out;
}

struct FsOut {
    @location(0) color: vec4<f32>,
    @builtin(frag_depth) depth: f32,
}

@fragment
fn fs_main(in: VsOut) -> FsOut {
    let r2 = dot(in.quad_uv, in.quad_uv);
    if r2 > 1.0 {
        discard;
    }
    let nz = sqrt(max(0.0, 1.0 - r2));
    let surface_rel = in.center_rel
        + (u.right_vec.xyz * in.quad_uv.x + u.up_vec.xyz * in.quad_uv.y - u.forward_vec.xyz * nz) * in.radius;
    let clip = u.view_proj * vec4<f32>(surface_rel, 1.0);
    let depth = select(0.0, clamp(clip.z / max(clip.w, 1e-6), 0.0, 1.0), clip.w > 0.0);

    let ldir = normalize(vec3<f32>(0.4, 0.6, 0.7));
    let n_view = normalize(vec3<f32>(in.quad_uv.x, in.quad_uv.y, nz));
    let diff = max(dot(n_view, ldir), 0.0);
    let shaded = in.color_linear * (0.30 + 0.70 * diff);

    var out: FsOut;
    out.color = vec4<f32>(shaded, 1.0);
    out.depth = depth;
    return out;
}
"#
}
