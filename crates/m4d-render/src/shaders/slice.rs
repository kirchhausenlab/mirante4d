use super::{common_atlas_wgsl, common_label_wgsl};

pub fn slice_shader_source(hardware_filterable: bool) -> String {
    let common = common_atlas_wgsl(hardware_filterable);
    let labels = common_label_wgsl();
    format!(
        r#"
{common}
{labels}

struct SliceUniforms {{
    origin_voxel_frac: vec4<f32>,
    origin_voxel_int: vec4<i32>,
    u_voxel_step: vec4<f32>,
    v_voxel_step: vec4<f32>,
    dataset_dims: vec4<u32>,
    page_slots: vec4<u32>,
    page_texels: vec4<u32>,
    bg_linear: vec4<f32>,
    params_u0: vec4<u32>,
    params_u1: vec4<u32>,
    scale_factors: vec4<f32>,
    level_scales: array<vec4<u32>, 12>,
}}

@group(1) @binding(0) var<uniform> u: SliceUniforms;

struct VsOut {{
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
}}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {{
    var p = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    let xy = p[idx];
    var out: VsOut;
    out.pos = vec4<f32>(xy, 0.0, 1.0);
    out.uv = vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5);
    return out;
}}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {{
    let du = (in.uv.x * 2.0 - 1.0) * u.scale_factors.x;
    let dv = (in.uv.y * 2.0 - 1.0) * u.scale_factors.y;
    let rel = u.origin_voxel_frac.xyz + u.u_voxel_step.xyz * du + u.v_voxel_step.xyz * dv;
    let rel_floor = vec3<i32>(floor(rel));
    let v_int = u.origin_voxel_int.xyz + rel_floor;
    let v_frac = rel - vec3<f32>(rel_floor);

    if v_int.x < 0 || v_int.y < 0 || v_int.z < 0 ||
       u32(v_int.x) >= u.dataset_dims.x || u32(v_int.y) >= u.dataset_dims.y || u32(v_int.z) >= u.dataset_dims.z {{
        return vec4<f32>(linear_to_srgb(u.bg_linear.rgb), 1.0);
    }}

    let target_lod = u.params_u0.x;
    let channel_count = u.params_u0.y;
    let page_mask = u.params_u0.z;
    let trilinear = u.params_u0.w;
    let level_count = max(u.params_u1.x, 1u);
    let page_max_probes = max(u.params_u1.y, 1u);
    let max_val_inv = u.scale_factors.z;

    let v_u = vec3<u32>(v_int);

    var accum = vec3<f32>(0.0);
    var any_hit = false;
    var any_void = false;

    for (var c: u32 = 0u; c < channel_count; c = c + 1u) {{
        let ch = channels[c];
        if (ch.flags & 1u) == 0u {{
            continue;
        }}
        var entry: PageTableEntry;
        entry.flags = 0u;
        var sample_local_v = vec3<f32>(0.0);
        var sample_lv_u = vec3<u32>(0u);
        for (var lod: u32 = target_lod; lod < level_count; lod = lod + 1u) {{
            let sc = u.level_scales[lod].xyz;
            let lv_u = v_u / sc;
            let e = lookup_page_table(lv_u.x / 64u, lv_u.y / 64u, lv_u.z / 64u, ch.channel_index, lod, page_mask, page_max_probes);
            if e.flags != 0u {{
                let lv_rem = vec3<f32>(v_u % sc);
                let lv_frac = (lv_rem + v_frac) / vec3<f32>(sc);
                sample_local_v = vec3<f32>(
                    f32(lv_u.x % 64u) + lv_frac.x,
                    f32(lv_u.y % 64u) + lv_frac.y,
                    f32(lv_u.z % 64u) + lv_frac.z
                );
                sample_lv_u = lv_u;
                entry = e;
                break;
            }}
        }}
        if entry.flags == 0u {{
            continue;
        }}
        if entry.flags == 4u {{
            any_void = true;
            continue;
        }}
        var raw_norm = 0.0;
        if entry.flags == 2u {{
            raw_norm = f32(entry.min_max & 0xFFFFu) * max_val_inv;
        }} else {{
            let page = entry.page_slot >> 24u;
            let slot = entry.page_slot & 0x00FFFFFFu;
            if entry.flags == 3u {{
                let mb = mask_base_for_slot(page, slot, u.page_slots.xyz);
                if mb != 0u && !is_mask_valid(mb, sample_lv_u.x % 64u, sample_lv_u.y % 64u, sample_lv_u.z % 64u) {{
                    any_void = true;
                    continue;
                }}
            }}
            raw_norm = sample_brick(page, slot, sample_local_v, u.page_slots.xyz, u.page_texels.xyz, trilinear);
        }}
        any_hit = true;
        let mapped = map_intensity(raw_norm, ch);
        accum = accum + shade_channel(mapped, ch) * ch.opacity;
    }}

    let miss_bg = select(u.bg_linear.rgb * 0.6, u.bg_linear.rgb, any_void);
    var out_linear = select(miss_bg, clamp(accum, vec3<f32>(0.0), vec3<f32>(1.0)), any_hit);
    if label_u.params.x != 0u {{
        let label_lod = label_u.params.w;
        let lsc = u.level_scales[label_lod].xyz;
        let llv = v_u / lsc;
        let le = lookup_label_entry(llv.x / 64u, llv.y / 64u, llv.z / 64u, label_u.params.y, label_lod, label_u.params.z, max(label_u.page_slots.w, 1u));
        if le.flags == 1u {{
            let lpage = le.page_slot >> 24u;
            let lslot = le.page_slot & 0x00FFFFFFu;
            let lbl = load_label_from_slot(lpage, lslot, llv.x % 64u, llv.y % 64u, llv.z % 64u);
            if lbl != 0u {{
                let pal = label_palette[lbl];
                if pal.a > 0.0 {{
                    out_linear = mix(out_linear, pal.rgb, label_u.opacity.x);
                }}
            }}
        }}
    }}
    return vec4<f32>(linear_to_srgb(clamp(out_linear, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}}
"#
    )
}

pub fn geom_line_shader_source() -> &'static str {
    r#"
struct GeomUniforms {
    view_proj: mat4x4<f32>,
}

@group(0) @binding(0) var<uniform> u: GeomUniforms;

struct VsIn {
    @location(0) pos: vec3<f32>,
    @location(1) color: vec3<f32>,
}

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) color: vec3<f32>,
}

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip_pos = u.view_proj * vec4<f32>(in.pos, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return vec4<f32>(in.color, 1.0);
}
"#
}

pub fn hover_sphere_shader_source() -> &'static str {
    r#"
struct HoverUniforms {
    view_proj: mat4x4<f32>,
    center_rel: vec4<f32>,
    right_vec: vec4<f32>,
    up_vec: vec4<f32>,
    color_linear: vec4<f32>,
    foveation_params: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: HoverUniforms;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) quad_uv: vec2<f32>,
}

fn forward_foveate_hover(ndc: vec2<f32>, center: vec2<f32>, k: f32) -> vec2<f32> {
    let d = ndc - center;
    let s = sign(d);
    let a = abs(d);
    let max_d = max(vec2<f32>(1.0) - s * center, vec2<f32>(0.05));
    let t = clamp(a / max_d, vec2<f32>(0.0), vec2<f32>(1.0));
    let w = log(vec2<f32>(1.0) + k * t) / log(1.0 + k);
    return center + s * w * max_d;
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    let q = corners[idx];
    let radius = u.center_rel.w;
    let world_rel = u.center_rel.xyz + (u.right_vec.xyz * q.x + u.up_vec.xyz * q.y) * radius;
    var clip = u.view_proj * vec4<f32>(world_rel, 1.0);
    if u.foveation_params.x > 0.001 && clip.w > 1e-5 {
        let lin_ndc = clip.xy / clip.w;
        let w_ndc = forward_foveate_hover(lin_ndc, u.foveation_params.yz, u.foveation_params.x);
        clip.x = w_ndc.x * clip.w;
        clip.y = w_ndc.y * clip.w;
    }
    var out: VsOut;
    out.clip_pos = clip;
    out.quad_uv = q;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let r2 = dot(in.quad_uv, in.quad_uv);
    if r2 > 1.0 {
        discard;
    }
    let radial = sqrt(r2);
    let nz = sqrt(max(0.0, 1.0 - r2));
    let shade = select(0.55 + 0.45 * nz, 1.0, u.color_linear.a > 0.5);
    var c = u.color_linear.rgb * shade;
    if radial >= 0.90 {
        let luma = dot(u.color_linear.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        c = select(vec3<f32>(1.0), vec3<f32>(0.0), luma > 0.35);
    }
    let srgb = vec3<f32>(
        select(1.055 * pow(clamp(c.r, 0.0, 1.0), 1.0 / 2.4) - 0.055, c.r * 12.92, c.r <= 0.0031308),
        select(1.055 * pow(clamp(c.g, 0.0, 1.0), 1.0 / 2.4) - 0.055, c.g * 12.92, c.g <= 0.0031308),
        select(1.055 * pow(clamp(c.b, 0.0, 1.0), 1.0 / 2.4) - 0.055, c.b * 12.92, c.b <= 0.0031308)
    );
    let alpha = 0.95;
    return vec4<f32>(srgb * alpha, alpha);
}
"#
}

pub fn slice_plane_3d_shader_source() -> &'static str {
    r#"
struct SlicePlane3dUniforms {
    view_proj: mat4x4<f32>,
    origin_rel: vec4<f32>,
    u_extent: vec4<f32>,
    v_extent: vec4<f32>,
    light_factor: vec4<f32>,
    box_min_rel: vec4<f32>,
    box_max_rel: vec4<f32>,
}

@group(0) @binding(0) var<uniform> u: SlicePlane3dUniforms;
@group(0) @binding(1) var slice_tex: texture_2d<f32>;
@group(0) @binding(2) var slice_sampler: sampler;

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) pos_rel: vec3<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0)
    );
    let c = corners[idx];
    let pos_rel = u.origin_rel.xyz + u.u_extent.xyz * c.x + u.v_extent.xyz * c.y;
    var out: VsOut;
    out.clip_pos = u.view_proj * vec4<f32>(pos_rel, 1.0);
    out.uv = vec2<f32>(c.x * 0.5 + 0.5, c.y * 0.5 + 0.5);
    out.pos_rel = pos_rel;
    return out;
}

fn srgb_to_lin_ch(c: f32) -> f32 {
    if c <= 0.04045 {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    if any(in.pos_rel < u.box_min_rel.xyz) || any(in.pos_rel > u.box_max_rel.xyz) {
        discard;
    }
    let s = textureSampleLevel(slice_tex, slice_sampler, in.uv, 0.0);
    let lin = vec3<f32>(srgb_to_lin_ch(s.r), srgb_to_lin_ch(s.g), srgb_to_lin_ch(s.b));
    return vec4<f32>(lin * u.light_factor.x, 1.0);
}
"#
}
