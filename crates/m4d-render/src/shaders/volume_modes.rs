use super::volume::VolumeChTier;
use super::volume_snippets::{
    empty_brick_skip_wgsl, label_brick_lookup_wgsl, label_step_check_wgsl, ray_step_coords_wgsl,
    sample_packed_brick_wgsl, scalar_brick_lookup_wgsl, tier_brick_vars,
};

pub(crate) fn all_dvr_body_wgsl(tier: VolumeChTier) -> String {
    let tv = tier_brick_vars(tier == VolumeChTier::One);
    let step_coords = ray_step_coords_wgsl();
    let lbl_lookup = label_brick_lookup_wgsl();
    let scalar_lookup = scalar_brick_lookup_wgsl("ch");
    let skip_empty = empty_brick_skip_wgsl();
    let lbl_step = label_step_check_wgsl(false);
    let sample_packed = sample_packed_brick_wgsl(tv.sample_brk, "");
    let brk_decls = tv.decls;
    let brk_reset = tv.reset;
    let read_brk = tv.read;
    let write_brk = tv.write;
    let set_org = tv.set_org;
    let ch_loop = tv.ch_loop;

    format!(
        r#"
{brk_decls}
    var cached_brick = vec3<i32>(-1, -1, -1);
    var brick_any_active = false;
    var dvr_rgb = vec3<f32>(0.0);
    var dvr_trans = 1.0;
    var brick_has_label = false;
    var brick_lbl_page = 0u;
    var brick_lbl_slot = 0u;
    let label_lod = label_u.params.w;
    var hit_opaque = false;
    var opaque_rgb = vec3<f32>(0.0);

    var t = t_enter + 0.5 * dt + ray_offset;
    for (var step: u32 = 0u; step < actual_steps; step = step + 1u) {{
{step_coords}
        if vi.x >= 0 && vi.y >= 0 && vi.z >= 0 &&
           u32(vi.x) < u.level_dims.x && u32(vi.y) < u.level_dims.y && u32(vi.z) < u.level_dims.z {{
            let vu = vec3<u32>(vi);
            let bx = vu.x / 64u;
            let by = vu.y / 64u;
            let bz = vu.z / 64u;
            let cur_brick = vec3<i32>(i32(bx), i32(by), i32(bz));

            if any(cur_brick != cached_brick) {{
                cached_brick = cur_brick;
                brick_any_active = false;
                brick_has_label = false;
                {brk_reset}
                {lbl_lookup}

                {ch_loop}
                    let ch = channels[c];
                    if (ch.flags & 1u) == 0u {{
                        continue;
                    }}
{scalar_lookup}
                    if entry.flags == 0u || entry.flags == 4u {{
                        continue;
                    }}
                    let b_max = f32(entry.min_max >> 16u) * max_val_inv;
                    if (ch.flags & 2u) == 0u && b_max <= ch.window_low {{
                        continue;
                    }}

                    brick_any_active = true;
                    var packed = 0u;
                    if entry.flags == 1u || entry.flags == 3u {{
                        let page = (entry.page_slot >> 24u) & 7u;
                        let slot = entry.page_slot & 0x007FFFFFu;
                        packed = (entry.flags << 30u) | ((found_lod & 15u) << 26u) | (page << 23u) | slot;
                        {set_org}
                    }} else {{
                        packed = (2u << 30u) | (entry.min_max & 0xFFFFu);
                    }}
                    {write_brk}
                }}
            }}

{skip_empty}
{lbl_step}

            var dvr_step_rgb = vec3<f32>(0.0);
            var dvr_step_sigma = 0.0;

            {ch_loop}
                let packed = {read_brk};
                let fl = packed >> 30u;
                if fl == 0u {{
                    continue;
                }}
                let ch = channels[c];
{sample_packed}
                let mapped = map_intensity(raw_norm, ch);
                if mapped > 0.0 && dvr_trans > 0.005 {{
                    let sigma = mapped * ch.dvr_density * ch.opacity;
                    dvr_step_rgb = dvr_step_rgb + shade_channel(mapped, ch) * sigma;
                    dvr_step_sigma = dvr_step_sigma + sigma;
                }}
            }}

            if dvr_step_sigma > 0.0 {{
                let alpha = 1.0 - exp(-dvr_step_sigma * dt * vox_per_unit);
                let step_col = dvr_step_rgb / dvr_step_sigma;
                dvr_rgb = dvr_rgb + dvr_trans * alpha * step_col;
                dvr_trans = dvr_trans * (1.0 - alpha);
                if dvr_trans <= 0.005 {{
                    break;
                }}
            }}
        }}

        t = t + dt;
        if t > t_exit {{
            break;
        }}
    }}

    let has_geom = geom_depth < 0.999999;
    let bg_rgb = select(u.bg_linear.rgb, vec3<f32>(0.0), passthrough);
    let geom_or_bg = select(bg_rgb, geom_rgba.rgb, has_geom);
    let behind_rgb = select(geom_or_bg, opaque_rgb, hit_opaque);
    let final_linear = dvr_rgb + dvr_trans * behind_rgb;
    let dvr_a = clamp(1.0 - dvr_trans, 0.0, 1.0);
    let out_alpha = select(1.0, select(dvr_a, 1.0, hit_opaque || has_geom), passthrough);
    return vec4<f32>(linear_to_srgb(clamp(final_linear, vec3<f32>(0.0), vec3<f32>(1.0))), out_alpha);
"#
    )
}
