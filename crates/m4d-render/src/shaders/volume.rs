use super::volume_general::general_body_wgsl;
use super::volume_iso::{all_iso_body_wgsl, all_iso_one_body_wgsl};
use super::volume_mip::{all_mip_multi_body_wgsl, all_mip_one_body_wgsl};
use super::volume_modes::all_dvr_body_wgsl;
use super::{common_atlas_wgsl, common_label_wgsl};
use crate::params::{ChannelAppearance, MAX_VOLUME_CHANNELS, RenderMode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VolumeChTier {
    One,
    Multi,
}

impl VolumeChTier {
    pub fn for_channels(channel_count: u32) -> Self {
        if channel_count <= 1 {
            Self::One
        } else {
            Self::Multi
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VolumeModeFamily {
    AllMip,
    AllDvr,
    AllIso,
    General,
}

impl VolumeModeFamily {
    pub fn from_appearances(appearances: &[ChannelAppearance]) -> Self {
        let mut has_mip = false;
        let mut has_dvr = false;
        let mut has_iso = false;
        for a in appearances
            .iter()
            .filter(|a| a.visible)
            .take(MAX_VOLUME_CHANNELS)
        {
            match a.mode {
                RenderMode::Mip => has_mip = true,
                RenderMode::Dvr => has_dvr = true,
                RenderMode::Iso => has_iso = true,
            }
        }
        match (has_mip, has_dvr, has_iso) {
            (true, false, false) | (false, false, false) => Self::AllMip,
            (false, true, false) => Self::AllDvr,
            (false, false, true) => Self::AllIso,
            _ => Self::General,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VolumePipelineKey {
    pub tier: VolumeChTier,
    pub mode: VolumeModeFamily,
}

impl VolumePipelineKey {
    pub fn label(self) -> String {
        let t = match self.tier {
            VolumeChTier::One => "ch1",
            VolumeChTier::Multi => "multi",
        };
        let m = match self.mode {
            VolumeModeFamily::AllMip => "mip",
            VolumeModeFamily::AllDvr => "dvr",
            VolumeModeFamily::AllIso => "iso",
            VolumeModeFamily::General => "gen",
        };
        format!("volume-{t}-{m}")
    }
}

fn multi_helpers_wgsl(need_mip: bool) -> &'static str {
    if need_mip {
        r#"
fn read_f4(v: vec4<f32>, i: u32) -> f32 {
    switch i {
        case 0u: { return v.x; }
        case 1u: { return v.y; }
        case 2u: { return v.z; }
        default: { return v.w; }
    }
}

fn read_u4(v: vec4<u32>, i: u32) -> u32 {
    switch i {
        case 0u: { return v.x; }
        case 1u: { return v.y; }
        case 2u: { return v.z; }
        default: { return v.w; }
    }
}

fn read_mip16(c: u32, m0: vec4<f32>, m1: vec4<f32>, m2: vec4<f32>, m3: vec4<f32>) -> f32 {
    if c < 4u {
        return read_f4(m0, c);
    }
    if c < 8u {
        return read_f4(m1, c - 4u);
    }
    if c < 12u {
        return read_f4(m2, c - 8u);
    }
    return read_f4(m3, c - 12u);
}

fn read_brk16(c: u32, b0: vec4<u32>, b1: vec4<u32>, b2: vec4<u32>, b3: vec4<u32>) -> u32 {
    if c < 4u {
        return read_u4(b0, c);
    }
    if c < 8u {
        return read_u4(b1, c - 4u);
    }
    if c < 12u {
        return read_u4(b2, c - 8u);
    }
    return read_u4(b3, c - 12u);
}

fn write_f4(v: vec4<f32>, i: u32, val: f32) -> vec4<f32> {
    switch i {
        case 0u: { return vec4<f32>(val, v.y, v.z, v.w); }
        case 1u: { return vec4<f32>(v.x, val, v.z, v.w); }
        case 2u: { return vec4<f32>(v.x, v.y, val, v.w); }
        default: { return vec4<f32>(v.x, v.y, v.z, val); }
    }
}

fn write_u4(v: vec4<u32>, i: u32, val: u32) -> vec4<u32> {
    switch i {
        case 0u: { return vec4<u32>(val, v.y, v.z, v.w); }
        case 1u: { return vec4<u32>(v.x, val, v.z, v.w); }
        case 2u: { return vec4<u32>(v.x, v.y, val, v.w); }
        default: { return vec4<u32>(v.x, v.y, v.z, val); }
    }
}
"#
    } else {
        r#"
fn read_u4(v: vec4<u32>, i: u32) -> u32 {
    switch i {
        case 0u: { return v.x; }
        case 1u: { return v.y; }
        case 2u: { return v.z; }
        default: { return v.w; }
    }
}

fn read_brk16(c: u32, b0: vec4<u32>, b1: vec4<u32>, b2: vec4<u32>, b3: vec4<u32>) -> u32 {
    if c < 4u {
        return read_u4(b0, c);
    }
    if c < 8u {
        return read_u4(b1, c - 4u);
    }
    if c < 12u {
        return read_u4(b2, c - 8u);
    }
    return read_u4(b3, c - 12u);
}

fn write_u4(v: vec4<u32>, i: u32, val: u32) -> vec4<u32> {
    switch i {
        case 0u: { return vec4<u32>(val, v.y, v.z, v.w); }
        case 1u: { return vec4<u32>(v.x, val, v.z, v.w); }
        case 2u: { return vec4<u32>(v.x, v.y, val, v.w); }
        default: { return vec4<u32>(v.x, v.y, v.z, val); }
    }
}
"#
    }
}

fn iso_helpers_wgsl() -> &'static str {
    r#"
fn sample_channel_at_rel(p_rel: vec3<f32>, ch_idx: u32, dir_slot: u32, target_lod: u32, level_count: u32, mask: u32, trilinear: u32, max_val_inv: f32) -> vec2<f32> {
    let v_rel = u.eye_level_voxel_frac.xyz + p_rel * u.inv_level_spacing.xyz;
    let vf = vec3<i32>(floor(v_rel));
    let vi = u.eye_level_voxel_int.xyz + vf;
    if vi.x < 0 || vi.y < 0 || vi.z < 0 ||
       u32(vi.x) >= u.level_dims.x || u32(vi.y) >= u.level_dims.y || u32(vi.z) >= u.level_dims.z {
        return vec2<f32>(0.0, 0.0);
    }
    let vu = vec3<u32>(vi);
    let frac = v_rel - vec3<f32>(vf);
    if u.scalar_dir_dims.x != 0u {
        let de = lookup_scalar_direct(vu.x / 64u, vu.y / 64u, vu.z / 64u, dir_slot);
        let fl = de.flags_page_slot >> 30u;
        if fl == 2u {
            if (de.flags_page_slot & 1u) != 0u {
                return vec2<f32>(0.0, 0.0);
            }
            return vec2<f32>(f32(de.min_max & 0xFFFFu) * max_val_inv, 1.0);
        }
        if fl == 1u || fl == 3u {
            let page = (de.flags_page_slot >> 24u) & 7u;
            let slot = de.flags_page_slot & 0x00FFFFFFu;
            if fl == 3u {
                let mb = mask_base_for_slot(page, slot, u.page_slots.xyz);
                if mb != 0u && !is_mask_valid(mb, vu.x % 64u, vu.y % 64u, vu.z % 64u) {
                    return vec2<f32>(0.0, 0.0);
                }
            }
            let local_v = vec3<f32>(
                f32(vu.x % 64u) + frac.x,
                f32(vu.y % 64u) + frac.y,
                f32(vu.z % 64u) + frac.z
            );
            return vec2<f32>(sample_brick(page, slot, local_v, u.page_slots.xyz, u.page_texels.xyz, trilinear), 1.0);
        }
    }
    for (var lod: u32 = target_lod; lod < level_count; lod = lod + 1u) {
        let r = u.level_rel_scale[lod].xyz;
        let fvi = vu / r;
        let entry = lookup_page_table(fvi.x / 64u, fvi.y / 64u, fvi.z / 64u, ch_idx, lod, mask, max(u.params_u1.w, 1u));
        if entry.flags == 0u {
            continue;
        }
        if entry.flags == 4u {
            return vec2<f32>(0.0, 0.0);
        }
        if entry.flags == 2u {
            return vec2<f32>(f32(entry.min_max & 0xFFFFu) * max_val_inv, 1.0);
        }
        let page = entry.page_slot >> 24u;
        let slot = entry.page_slot & 0x00FFFFFFu;
        if entry.flags == 3u {
            let mb = mask_base_for_slot(page, slot, u.page_slots.xyz);
            if mb != 0u && !is_mask_valid(mb, fvi.x % 64u, fvi.y % 64u, fvi.z % 64u) {
                return vec2<f32>(0.0, 0.0);
            }
        }
        let rem = vec3<f32>(vu % r);
        let ffrac = (rem + frac) / vec3<f32>(r);
        let local_v = vec3<f32>(
            f32(fvi.x % 64u) + ffrac.x,
            f32(fvi.y % 64u) + ffrac.y,
            f32(fvi.z % 64u) + ffrac.z
        );
        return vec2<f32>(sample_brick(page, slot, local_v, u.page_slots.xyz, u.page_texels.xyz, trilinear), 1.0);
    }
    return vec2<f32>(0.0, 0.0);
}

fn iso_side(val: f32, ch: ChannelGpu) -> i32 {
    if val < ch.iso_low {
        return -1;
    }
    if val > ch.iso_high {
        return 1;
    }
    return 0;
}

fn set_iso_code(state: u32, c: u32, code: u32) -> u32 {
    let shift = c * 2u;
    return (state & ~(3u << shift)) | ((code & 3u) << shift);
}
"#
}

fn label_helpers_wgsl() -> &'static str {
    r#"
fn lookup_label_fast(bx: u32, by: u32, bz: u32, label_lod: u32) -> u32 {
    if u.label_dir_dims.w != 0u {
        let idx = (bz * u.label_dir_dims.y + by) * u.label_dir_dims.x + bx;
        return label_direct_dir[idx];
    }
    let e = lookup_label_entry(bx, by, bz, label_u.params.y, label_lod, label_u.params.z, max(label_u.page_slots.w, 1u));
    if e.flags == 1u {
        return (1u << 30u) | (e.page_slot & 0x3FFFFFFFu);
    }
    return 0u;
}

fn sample_label_at_rel(p_rel: vec3<f32>, label_lod: u32) -> u32 {
    let v_rel = u.eye_level_voxel_frac.xyz + p_rel * u.inv_level_spacing.xyz;
    let vf = vec3<i32>(floor(v_rel));
    let vi = u.eye_level_voxel_int.xyz + vf;
    if vi.x < 0 || vi.y < 0 || vi.z < 0 ||
       u32(vi.x) >= u.level_dims.x || u32(vi.y) >= u.level_dims.y || u32(vi.z) >= u.level_dims.z {
        return 0u;
    }
    let vu = vec3<u32>(vi);
    let r = u.level_rel_scale[label_lod].xyz;
    let fvi = vu / r;
    let packed = lookup_label_fast(fvi.x / 64u, fvi.y / 64u, fvi.z / 64u, label_lod);
    if packed != 0u {
        let page = (packed >> 24u) & 7u;
        let slot = packed & 0x00FFFFFFu;
        return load_label_from_slot(page, slot, fvi.x % 64u, fvi.y % 64u, fvi.z % 64u);
    }
    return 0u;
}
"#
}

pub fn volume_shader_source(hardware_filterable: bool, key: VolumePipelineKey) -> String {
    let common = common_atlas_wgsl(hardware_filterable);
    let labels_common = common_label_wgsl();
    let label_helpers = label_helpers_wgsl();
    let need_iso = matches!(
        key.mode,
        VolumeModeFamily::AllIso | VolumeModeFamily::General
    );
    let iso_helpers = if need_iso { iso_helpers_wgsl() } else { "" };
    let need_multi_helpers =
        key.tier == VolumeChTier::Multi || key.mode == VolumeModeFamily::General;
    let need_mip_helpers = matches!(
        key.mode,
        VolumeModeFamily::AllMip | VolumeModeFamily::General
    );
    let multi_helpers = if need_multi_helpers {
        multi_helpers_wgsl(need_mip_helpers)
    } else {
        ""
    };
    let ch_count_expr = if key.tier == VolumeChTier::One && key.mode != VolumeModeFamily::General {
        "min(u.params_u0.y, 1u)"
    } else {
        "min(u.params_u0.y, 16u)"
    };
    let body = match (key.mode, key.tier) {
        (VolumeModeFamily::AllMip, VolumeChTier::One) => all_mip_one_body_wgsl(hardware_filterable),
        (VolumeModeFamily::AllMip, VolumeChTier::Multi) => all_mip_multi_body_wgsl(),
        (VolumeModeFamily::AllIso, VolumeChTier::One) => all_iso_one_body_wgsl(hardware_filterable),
        (VolumeModeFamily::AllIso, VolumeChTier::Multi) => all_iso_body_wgsl(VolumeChTier::Multi),
        (VolumeModeFamily::AllDvr, tier) => all_dvr_body_wgsl(tier),
        (VolumeModeFamily::General, _) => general_body_wgsl(),
    };

    format!(
        r#"
{common}
{labels_common}

struct DirectDirEntry {{
    flags_page_slot: u32,
    min_max: u32,
}}

struct VolumeUniforms {{
    inv_view_proj: mat4x4<f32>,
    eye_level_voxel_int: vec4<i32>,
    eye_level_voxel_frac: vec4<f32>,
    clip_min_rel: vec4<f32>,
    clip_max_rel: vec4<f32>,
    inv_level_spacing: vec4<f32>,
    level_dims: vec4<u32>,
    page_slots: vec4<u32>,
    page_texels: vec4<u32>,
    bg_linear: vec4<f32>,
    light_dir: vec4<f32>,
    light_params: vec4<f32>,
    ray_params: vec4<f32>,
    params_u0: vec4<u32>,
    params_u1: vec4<u32>,
    scalar_dir_dims: vec4<u32>,
    scalar_dir_origin: vec4<u32>,
    label_dir_dims: vec4<u32>,
    foveation_params: vec4<f32>,
    clip_plane_rel: vec4<f32>,
    level_rel_scale: array<vec4<u32>, 12>,
}}

@group(1) @binding(0) var<uniform> u: VolumeUniforms;
@group(1) @binding(1) var geom_color_tex: texture_2d<f32>;
@group(1) @binding(2) var geom_depth_tex: texture_depth_2d;
@group(1) @binding(3) var<storage, read> scalar_direct_dir: array<DirectDirEntry>;
@group(1) @binding(4) var<storage, read> label_direct_dir: array<u32>;
@group(1) @binding(5) var out_tex: texture_storage_2d<rgba8unorm, write>;

fn intersect_aabb(ro: vec3<f32>, inv_rd: vec3<f32>, bmin: vec3<f32>, bmax: vec3<f32>) -> vec2<f32> {{
    let t0 = (bmin - ro) * inv_rd;
    let t1 = (bmax - ro) * inv_rd;
    let tmin = min(t0, t1);
    let tmax = max(t0, t1);
    let enter = max(max(tmin.x, tmin.y), tmin.z);
    let exit = min(min(tmax.x, tmax.y), tmax.z);
    return vec2<f32>(enter, exit);
}}

fn hash_jitter(p: vec2<f32>, seed: u32) -> f32 {{
    let n = sin(dot(p, vec2<f32>(12.9898, 78.233)) + f32(seed) * 0.713) * 43758.5453;
    return fract(n);
}}

fn lookup_scalar_direct(bx: u32, by: u32, bz: u32, dir_slot: u32) -> DirectDirEntry {{
    if dir_slot >= u.scalar_dir_origin.w || bx < u.scalar_dir_origin.x || by < u.scalar_dir_origin.y || bz < u.scalar_dir_origin.z {{
        return DirectDirEntry(0u, 0u);
    }}
    let rx = bx - u.scalar_dir_origin.x;
    let ry = by - u.scalar_dir_origin.y;
    let rz = bz - u.scalar_dir_origin.z;
    if rx >= u.scalar_dir_dims.x || ry >= u.scalar_dir_dims.y || rz >= u.scalar_dir_dims.z {{
        return DirectDirEntry(0u, 0u);
    }}
    let idx = dir_slot * u.scalar_dir_dims.w + (rz * u.scalar_dir_dims.y + ry) * u.scalar_dir_dims.x + rx;
    return scalar_direct_dir[idx];
}}

{label_helpers}
{iso_helpers}
{multi_helpers}

fn inverse_foveate(w_ndc: vec2<f32>, center: vec2<f32>, k: f32) -> vec2<f32> {{
    let d = w_ndc - center;
    let s = sign(d);
    let a = abs(d);
    let max_d = max(vec2<f32>(1.0) - s * center, vec2<f32>(0.05));
    let u_n = clamp(a / max_d, vec2<f32>(0.0), vec2<f32>(1.0));
    let t = (exp(u_n * log(1.0 + k)) - vec2<f32>(1.0)) / k;
    return center + s * t * max_d;
}}

fn shade_volume_pixel(pixel: vec2<i32>, pos_xy: vec2<f32>, uv: vec2<f32>) -> vec4<f32> {{
    var ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    var geom_px = pixel;
    var geom_rgba = textureLoad(geom_color_tex, pixel, 0);
    var geom_depth = textureLoad(geom_depth_tex, pixel, 0);

    if u.foveation_params.x > 0.001 {{
        ndc = inverse_foveate(ndc, u.foveation_params.yz, u.foveation_params.x);
        let gdims = vec2<i32>(textureDimensions(geom_color_tex));
        let guv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        geom_px = clamp(
            vec2<i32>(floor(guv * vec2<f32>(gdims))),
            vec2<i32>(0),
            gdims - vec2<i32>(1)
        );
        geom_rgba = textureLoad(geom_color_tex, geom_px, 0);
        geom_depth = textureLoad(geom_depth_tex, geom_px, 0);
        if geom_depth >= 0.999999 {{
            var best_d = geom_depth;
            var best_c = geom_rgba;
            let offsets = array<vec2<i32>, 4>(
                vec2<i32>(-1, 0),
                vec2<i32>(1, 0),
                vec2<i32>(0, -1),
                vec2<i32>(0, 1)
            );
            for (var oi: u32 = 0u; oi < 4u; oi = oi + 1u) {{
                let np = clamp(geom_px + offsets[oi], vec2<i32>(0), gdims - vec2<i32>(1));
                let nd = textureLoad(geom_depth_tex, np, 0);
                if nd < best_d {{
                    best_d = nd;
                    best_c = textureLoad(geom_color_tex, np, 0);
                }}
            }}
            geom_depth = best_d;
            geom_rgba = best_c;
        }}
    }}

    let near_h = u.inv_view_proj * vec4<f32>(ndc, 0.0, 1.0);
    let far_h = u.inv_view_proj * vec4<f32>(ndc, 1.0, 1.0);
    let ro = near_h.xyz / near_h.w;
    let far_p = far_h.xyz / far_h.w;
    let ray_vec = far_p - ro;
    let ray_len = max(length(ray_vec), 1e-6);
    let rd = ray_vec / ray_len;

    let inv_rd = vec3<f32>(
        select(1e30, 1.0 / rd.x, abs(rd.x) > 1e-12),
        select(1e30, 1.0 / rd.y, abs(rd.y) > 1e-12),
        select(1e30, 1.0 / rd.z, abs(rd.z) > 1e-12)
    );
    let hit = intersect_aabb(ro, inv_rd, u.clip_min_rel.xyz, u.clip_max_rel.xyz);
    var t_enter = max(hit.x, 0.0);
    var t_exit = hit.y;
    var clipped_entry = false;
    let passthrough = u.foveation_params.w > 0.5;

    let cp_n = u.clip_plane_rel.xyz;
    if dot(cp_n, cp_n) > 0.25 {{
        let s0 = dot(cp_n, ro) + u.clip_plane_rel.w;
        let denom = dot(cp_n, rd);
        if abs(denom) < 1e-7 {{
            if s0 < 0.0 {{
                t_exit = t_enter - 1.0;
            }}
        }} else {{
            let t_plane = -s0 / denom;
            if denom > 0.0 {{
                if t_plane > t_enter {{
                    t_enter = t_plane;
                    clipped_entry = true;
                }}
            }} else {{
                t_exit = min(t_exit, t_plane);
            }}
        }}
    }}

    if geom_depth < 0.999999 {{
        let g_h = u.inv_view_proj * vec4<f32>(ndc, geom_depth, 1.0);
        let g_p = g_h.xyz / g_h.w;
        let t_geom = dot(g_p - ro, rd);
        t_exit = min(t_exit, t_geom);
    }}

    if t_exit <= t_enter {{
        if geom_depth < 0.999999 {{
            return vec4<f32>(linear_to_srgb(clamp(geom_rgba.rgb, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
        }}
        if passthrough {{
            return vec4<f32>(0.0, 0.0, 0.0, 0.0);
        }}
        return vec4<f32>(linear_to_srgb(clamp(u.bg_linear.rgb, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
    }}

    let target_lod = u.params_u0.x;
    let channel_count = {ch_count_expr};
    let page_mask = u.params_u0.z;
    let page_max_probes = max(u.params_u1.w, 1u);
    let trilinear = u.params_u0.w;
    let max_steps = u.params_u1.x;
    let jitter_mode = u.params_u1.y;
    let level_count = max(u.params_u1.z, 1u);
    let max_val_inv = u.ray_params.z;
    let jitter_strength = u.ray_params.w;

    let step_vox = 1.0 / max(u.ray_params.x, 0.125);
    let dir_vox = rd * u.inv_level_spacing.xyz;
    let vox_per_unit = max(length(dir_vox), 1e-6);
    let step_dist = step_vox / vox_per_unit;
    let dist_span = t_exit - t_enter;
    let raw_steps = u32(ceil(dist_span / step_dist));
    let actual_steps = min(max(raw_steps, 1u), max_steps);
    let dt = dist_span / f32(actual_steps);
    let inv_page_texels = vec3<f32>(1.0) / vec3<f32>(u.page_texels.xyz);

    var ray_offset = 0.0;
    if jitter_mode == 1u {{
        ray_offset = (hash_jitter(pos_xy, 1u) - 0.5) * jitter_strength * dt;
    }}
{body}
}}

@compute @workgroup_size(8, 8, 1)
fn cs_main(@builtin(global_invocation_id) gid: vec3<u32>) {{
    let dims = textureDimensions(out_tex);
    if gid.x >= dims.x || gid.y >= dims.y {{
        return;
    }}
    let pixel = vec2<i32>(i32(gid.x), i32(gid.y));
    let pos_xy = vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5);
    let uv = pos_xy / vec2<f32>(dims);
    textureStore(out_tex, pixel, shade_volume_pixel(pixel, pos_xy, uv));
}}
"#
    )
}
