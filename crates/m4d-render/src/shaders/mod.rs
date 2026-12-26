mod slice;
mod volume;
mod volume_general;
mod volume_iso;
mod volume_mip;
mod volume_modes;
mod volume_snippets;

pub use slice::{
    geom_line_shader_source, hover_sphere_shader_source, slice_plane_3d_shader_source,
    slice_shader_source,
};
pub use volume::{VolumeChTier, VolumeModeFamily, VolumePipelineKey, volume_shader_source};

pub(crate) fn common_label_wgsl() -> &'static str {
    r#"
struct LabelUniforms {
    page_slots: vec4<u32>,
    params: vec4<u32>,
    opacity: vec4<f32>,
}

@group(2) @binding(0) var<storage, read> label_page_table: array<PageTableEntry>;
@group(2) @binding(1) var<storage, read> label_palette: array<vec4<f32>>;
@group(2) @binding(2) var label_page_0: texture_3d<u32>;
@group(2) @binding(3) var label_page_1: texture_3d<u32>;
@group(2) @binding(4) var label_page_2: texture_3d<u32>;
@group(2) @binding(5) var label_page_3: texture_3d<u32>;
@group(2) @binding(6) var<uniform> label_u: LabelUniforms;

fn lookup_label_entry(bx: u32, by: u32, bz: u32, ch: u32, lod: u32, mask: u32, max_probes: u32) -> PageTableEntry {
    let cl = (ch << 8u) | (lod & 0xFFu);
    var idx = brick_hash(bx, by, bz, cl) & mask;
    var empty: PageTableEntry;
    empty.flags = 0u;
    for (var probe: u32 = 0u; probe < max_probes; probe = probe + 1u) {
        let e = label_page_table[idx];
        if e.flags == 0u {
            return empty;
        }
        if e.bx == bx && e.by == by && e.bz == bz && e.channel_lod == cl {
            return e;
        }
        idx = (idx + 1u) & mask;
    }
    return empty;
}

fn load_label_from_slot(page: u32, slot: u32, lx: u32, ly: u32, lz: u32) -> u32 {
    let sx = label_u.page_slots.x;
    let sy = label_u.page_slots.y;
    let ox = (slot % sx) * 64u + min(lx, 63u);
    let oy = ((slot / sx) % sy) * 64u + min(ly, 63u);
    let oz = (slot / (sx * sy)) * 64u + min(lz, 63u);
    let coord = vec3<i32>(i32(ox), i32(oy), i32(oz));
    switch page {
        case 0u: { return textureLoad(label_page_0, coord, 0).r; }
        case 1u: { return textureLoad(label_page_1, coord, 0).r; }
        case 2u: { return textureLoad(label_page_2, coord, 0).r; }
        default: { return textureLoad(label_page_3, coord, 0).r; }
    }
}

fn load_label_voxel(bx: u32, by: u32, bz: u32, lx: u32, ly: u32, lz: u32, lod: u32) -> u32 {
    if label_u.params.x == 0u {
        return 0u;
    }
    let entry = lookup_label_entry(bx, by, bz, label_u.params.y, lod, label_u.params.z, max(label_u.page_slots.w, 1u));
    if entry.flags != 1u {
        return 0u;
    }
    let page = entry.page_slot >> 24u;
    let slot = entry.page_slot & 0x00FFFFFFu;
    return load_label_from_slot(page, slot, lx, ly, lz);
}
"#
}

pub(crate) fn common_atlas_wgsl(hardware_filterable: bool) -> String {
    let tex_type = if hardware_filterable {
        "texture_3d<f32>"
    } else {
        "texture_3d<u32>"
    };
    let sample_fn = if hardware_filterable {
        r#"
fn sample_page_linear(page: u32, uvw: vec3<f32>) -> f32 {
    switch page {
        case 0u: { return textureSampleLevel(atlas_page_0, atlas_sampler_linear, uvw, 0.0).r; }
        case 1u: { return textureSampleLevel(atlas_page_1, atlas_sampler_linear, uvw, 0.0).r; }
        case 2u: { return textureSampleLevel(atlas_page_2, atlas_sampler_linear, uvw, 0.0).r; }
        case 3u: { return textureSampleLevel(atlas_page_3, atlas_sampler_linear, uvw, 0.0).r; }
        case 4u: { return textureSampleLevel(atlas_page_4, atlas_sampler_linear, uvw, 0.0).r; }
        case 5u: { return textureSampleLevel(atlas_page_5, atlas_sampler_linear, uvw, 0.0).r; }
        case 6u: { return textureSampleLevel(atlas_page_6, atlas_sampler_linear, uvw, 0.0).r; }
        default: { return textureSampleLevel(atlas_page_7, atlas_sampler_linear, uvw, 0.0).r; }
    }
}

fn sample_page_nearest(page: u32, uvw: vec3<f32>) -> f32 {
    switch page {
        case 0u: { return textureSampleLevel(atlas_page_0, atlas_sampler_nearest, uvw, 0.0).r; }
        case 1u: { return textureSampleLevel(atlas_page_1, atlas_sampler_nearest, uvw, 0.0).r; }
        case 2u: { return textureSampleLevel(atlas_page_2, atlas_sampler_nearest, uvw, 0.0).r; }
        case 3u: { return textureSampleLevel(atlas_page_3, atlas_sampler_nearest, uvw, 0.0).r; }
        case 4u: { return textureSampleLevel(atlas_page_4, atlas_sampler_nearest, uvw, 0.0).r; }
        case 5u: { return textureSampleLevel(atlas_page_5, atlas_sampler_nearest, uvw, 0.0).r; }
        case 6u: { return textureSampleLevel(atlas_page_6, atlas_sampler_nearest, uvw, 0.0).r; }
        default: { return textureSampleLevel(atlas_page_7, atlas_sampler_nearest, uvw, 0.0).r; }
    }
}

fn brick_origin_precomp(slot: u32, page_slots: vec3<u32>, inv_page_texels: vec3<f32>) -> vec3<f32> {
    let sx = page_slots.x;
    let sy = page_slots.y;
    let lx = slot % sx;
    let ly = (slot / sx) % sy;
    let lz = slot / (sx * sy);
    return vec3<f32>(f32(lx * 66u) + 1.0, f32(ly * 66u) + 1.0, f32(lz * 66u) + 1.0) * inv_page_texels;
}

fn sample_brick_precomp(page: u32, origin_uvw: vec3<f32>, local_v: vec3<f32>, _page_texels: vec3<u32>, inv_page_texels: vec3<f32>, trilinear: u32) -> f32 {
    let uvw = origin_uvw + clamp(local_v, vec3<f32>(0.0), vec3<f32>(64.0)) * inv_page_texels;
    if trilinear != 0u {
        return sample_page_linear(page, uvw);
    }
    return sample_page_nearest(page, uvw);
}

fn sample_brick(page: u32, slot: u32, local_v: vec3<f32>, page_slots: vec3<u32>, page_texels: vec3<u32>, trilinear: u32) -> f32 {
    let inv = vec3<f32>(1.0) / vec3<f32>(page_texels);
    let origin_uvw = brick_origin_precomp(slot, page_slots, inv);
    return sample_brick_precomp(page, origin_uvw, local_v, page_texels, inv, trilinear);
}
"#
    } else {
        r#"
fn load_page_u16(page: u32, coord: vec3<i32>) -> f32 {
    var v: u32 = 0u;
    switch page {
        case 0u: { v = textureLoad(atlas_page_0, coord, 0).r; }
        case 1u: { v = textureLoad(atlas_page_1, coord, 0).r; }
        case 2u: { v = textureLoad(atlas_page_2, coord, 0).r; }
        case 3u: { v = textureLoad(atlas_page_3, coord, 0).r; }
        case 4u: { v = textureLoad(atlas_page_4, coord, 0).r; }
        case 5u: { v = textureLoad(atlas_page_5, coord, 0).r; }
        case 6u: { v = textureLoad(atlas_page_6, coord, 0).r; }
        default: { v = textureLoad(atlas_page_7, coord, 0).r; }
    }
    return f32(v) / 65535.0;
}

fn brick_origin_precomp(slot: u32, page_slots: vec3<u32>, _inv_page_texels: vec3<f32>) -> vec3<f32> {
    let sx = page_slots.x;
    let sy = page_slots.y;
    let lx = slot % sx;
    let ly = (slot / sx) % sy;
    let lz = slot / (sx * sy);
    return vec3<f32>(f32(lx * 66u), f32(ly * 66u), f32(lz * 66u));
}

fn sample_brick_precomp(page: u32, origin_f: vec3<f32>, local_v: vec3<f32>, page_texels: vec3<u32>, _inv_page_texels: vec3<f32>, trilinear: u32) -> f32 {
    let origin = vec3<i32>(origin_f);
    let p = clamp(local_v, vec3<f32>(0.0), vec3<f32>(64.0)) + vec3<f32>(1.0);
    let max_c = vec3<i32>(page_texels) - vec3<i32>(1);
    if trilinear == 0u {
        let c = clamp(origin + vec3<i32>(floor(p)), vec3<i32>(0), max_c);
        return load_page_u16(page, c);
    }
    let pf = p - vec3<f32>(0.5);
    let base = vec3<i32>(floor(pf));
    let f = pf - vec3<f32>(base);
    let c0 = clamp(origin + base, vec3<i32>(0), max_c);
    let c1 = clamp(origin + base + vec3<i32>(1), vec3<i32>(0), max_c);
    let v000 = load_page_u16(page, vec3<i32>(c0.x, c0.y, c0.z));
    let v100 = load_page_u16(page, vec3<i32>(c1.x, c0.y, c0.z));
    let v010 = load_page_u16(page, vec3<i32>(c0.x, c1.y, c0.z));
    let v110 = load_page_u16(page, vec3<i32>(c1.x, c1.y, c0.z));
    let v001 = load_page_u16(page, vec3<i32>(c0.x, c0.y, c1.z));
    let v101 = load_page_u16(page, vec3<i32>(c1.x, c0.y, c1.z));
    let v011 = load_page_u16(page, vec3<i32>(c0.x, c1.y, c1.z));
    let v111 = load_page_u16(page, vec3<i32>(c1.x, c1.y, c1.z));
    let x00 = mix(v000, v100, f.x);
    let x10 = mix(v010, v110, f.x);
    let x01 = mix(v001, v101, f.x);
    let x11 = mix(v011, v111, f.x);
    let y0 = mix(x00, x10, f.y);
    let y1 = mix(x01, x11, f.y);
    return mix(y0, y1, f.z);
}

fn sample_brick(page: u32, slot: u32, local_v: vec3<f32>, page_slots: vec3<u32>, page_texels: vec3<u32>, trilinear: u32) -> f32 {
    let inv = vec3<f32>(1.0) / vec3<f32>(page_texels);
    let origin_f = brick_origin_precomp(slot, page_slots, inv);
    return sample_brick_precomp(page, origin_f, local_v, page_texels, inv, trilinear);
}
"#
    };

    format!(
        r#"
struct PageTableEntry {{
    bx: u32,
    by: u32,
    bz: u32,
    channel_lod: u32,
    page_slot: u32,
    min_max: u32,
    flags: u32,
    _pad: u32,
}}

struct ChannelGpu {{
    color_rgb: vec3<f32>,
    opacity: f32,
    window_low: f32,
    window_high: f32,
    inv_gamma: f32,
    dvr_density: f32,
    iso_low: f32,
    iso_high: f32,
    mode: u32,
    lut_index: u32,
    flags: u32,
    channel_index: u32,
    dir_slot: u32,
    _pad1: u32,
}}

@group(0) @binding(0) var<storage, read> page_table: array<PageTableEntry>;
@group(0) @binding(1) var<storage, read> channels: array<ChannelGpu>;
@group(0) @binding(2) var<storage, read> luts: array<vec4<f32>>;
@group(0) @binding(3) var atlas_sampler_linear: sampler;
@group(0) @binding(4) var atlas_sampler_nearest: sampler;
@group(0) @binding(5) var atlas_page_0: {tex_type};
@group(0) @binding(6) var atlas_page_1: {tex_type};
@group(0) @binding(7) var atlas_page_2: {tex_type};
@group(0) @binding(8) var atlas_page_3: {tex_type};
@group(0) @binding(9) var atlas_page_4: {tex_type};
@group(0) @binding(10) var atlas_page_5: {tex_type};
@group(0) @binding(11) var atlas_page_6: {tex_type};
@group(0) @binding(12) var atlas_page_7: {tex_type};
@group(0) @binding(13) var<storage, read> mask_pool: array<u32>;

fn mask_base_for_slot(page: u32, slot: u32, page_slots: vec3<u32>) -> u32 {{
    let slots_per_page = page_slots.x * page_slots.y * page_slots.z;
    return mask_pool[page * slots_per_page + slot];
}}

fn is_mask_valid(mask_base: u32, lx: u32, ly: u32, lz: u32) -> bool {{
    let idx = (min(lz, 63u) << 12u) | (min(ly, 63u) << 6u) | min(lx, 63u);
    let word = mask_pool[mask_base + (idx >> 5u)];
    return (word & (1u << (idx & 31u))) != 0u;
}}

fn rotl32(v: u32, r: u32) -> u32 {{
    return (v << r) | (v >> (32u - r));
}}

fn brick_hash(bx: u32, by: u32, bz: u32, cl: u32) -> u32 {{
    var h: u32 = bx * 0x9E3779B1u;
    h = h ^ (by * 0x85EBCA77u);
    h = rotl32(h, 13u) * 0xC2B2AE3Du;
    h = h ^ (bz * 0x27D4EB2Fu);
    h = rotl32(h, 15u) * 0x165667B1u;
    h = h ^ cl;
    h = h ^ (h >> 16u);
    h = h * 0x7FEB352Du;
    h = h ^ (h >> 15u);
    h = h * 0x846CA68Bu;
    return h ^ (h >> 16u);
}}

fn lookup_page_table(bx: u32, by: u32, bz: u32, ch: u32, lod: u32, mask: u32, max_probes: u32) -> PageTableEntry {{
    let cl = (ch << 8u) | (lod & 0xFFu);
    var idx = brick_hash(bx, by, bz, cl) & mask;
    var empty: PageTableEntry;
    empty.flags = 0u;
    for (var probe: u32 = 0u; probe < max_probes; probe = probe + 1u) {{
        let e = page_table[idx];
        if e.flags == 0u {{
            return empty;
        }}
        if e.bx == bx && e.by == by && e.bz == bz && e.channel_lod == cl {{
            return e;
        }}
        idx = (idx + 1u) & mask;
    }}
    return empty;
}}

fn map_intensity(raw_norm: f32, ch: ChannelGpu) -> f32 {{
    let span = max(ch.window_high - ch.window_low, 1e-6);
    var t = clamp((raw_norm - ch.window_low) / span, 0.0, 1.0);
    if (ch.flags & 2u) != 0u {{
        t = 1.0 - t;
    }}
    return pow(t, ch.inv_gamma);
}}

fn shade_channel(mapped: f32, ch: ChannelGpu) -> vec3<f32> {{
    if ch.lut_index == 0u {{
        return ch.color_rgb * mapped;
    }}
    let base = ch.lut_index * 256u;
    let scaled = clamp(mapped, 0.0, 1.0) * 255.0;
    let i0 = u32(floor(scaled));
    let i1 = min(i0 + 1u, 255u);
    let frac = scaled - f32(i0);
    return mix(luts[base + i0].rgb, luts[base + i1].rgb, frac);
}}

fn linear_to_srgb_channel(c: f32) -> f32 {{
    let x = clamp(c, 0.0, 1.0);
    if x <= 0.0031308 {{
        return x * 12.92;
    }}
    return 1.055 * pow(x, 1.0 / 2.4) - 0.055;
}}

fn linear_to_srgb(rgb: vec3<f32>) -> vec3<f32> {{
    return vec3<f32>(
        linear_to_srgb_channel(rgb.r),
        linear_to_srgb_channel(rgb.g),
        linear_to_srgb_channel(rgb.b)
    );
}}

{sample_fn}
"#
    )
}
