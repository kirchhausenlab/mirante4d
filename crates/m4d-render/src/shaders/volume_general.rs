use super::volume_snippets::{
    empty_brick_skip_wgsl, iso_surface_shade_wgsl, label_brick_lookup_wgsl, label_decls_wgsl,
    label_step_check_wgsl, ray_step_coords_wgsl, sample_packed_brick_wgsl,
    scalar_brick_lookup_wgsl, tier_brick_vars,
};

pub(crate) fn general_body_wgsl() -> String {
    let tv = tier_brick_vars(false);
    let step_coords = ray_step_coords_wgsl();
    let lbl_decls = label_decls_wgsl(true);
    let lbl_lookup = label_brick_lookup_wgsl();
    let scalar_lookup = scalar_brick_lookup_wgsl("ch");
    let skip_empty = empty_brick_skip_wgsl();
    let lbl_step = label_step_check_wgsl(true);
    let sample_packed = sample_packed_brick_wgsl(
        tv.sample_brk,
        "if ch.mode == 2u { iso_state = set_iso_code(iso_state, c, 0u); }",
    );
    let iso_shade = iso_surface_shade_wgsl("sample_t", "prev_code");
    let brk_decls = tv.decls;
    let brk_reset = tv.reset;
    let set_org = tv.set_org;
    let write_brk = tv.write;

    format!(
        r#"
    var mip0 = vec4<f32>(-1.0);
    var mip1 = vec4<f32>(-1.0);
    var mip2 = vec4<f32>(-1.0);
    var mip3 = vec4<f32>(-1.0);
{brk_decls}
    var iso_state = 0u;
    var any_mip_or_iso = false;
    var any_dvr_or_iso = false;
    var mip_remaining_mask = 0u;

    for (var c: u32 = 0u; c < channel_count; c = c + 1u) {{
        let ch = channels[c];
        if (ch.flags & 1u) == 0u {{
            continue;
        }}
        if ch.mode == 0u {{
            any_mip_or_iso = true;
            mip_remaining_mask = mip_remaining_mask | (1u << c);
        }} else if ch.mode == 1u {{
            any_dvr_or_iso = true;
        }} else {{
            any_mip_or_iso = true;
            any_dvr_or_iso = true;
        }}
    }}

    var cached_brick = vec3<i32>(-1, -1, -1);
    var brick_any_active = false;
    var dvr_rgb = vec3<f32>(0.0);
    var dvr_trans = 1.0;
{lbl_decls}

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

                for (var c: u32 = 0u; c < channel_count; c = c + 1u) {{
                    let ch = channels[c];
                    if (ch.flags & 1u) == 0u {{
                        continue;
                    }}
{scalar_lookup}
                    if entry.flags == 0u || entry.flags == 4u {{
                        if ch.mode == 2u {{
                            iso_state = set_iso_code(iso_state, c, 0u);
                        }}
                        continue;
                    }}
                    let b_max = f32(entry.min_max >> 16u) * max_val_inv;
                    let b_min = f32(entry.min_max & 0xFFFFu) * max_val_inv;
                    if ch.mode == 0u {{
                        let inv_c = (ch.flags & 2u) != 0u;
                        let span_c = max(ch.window_high - ch.window_low, 1e-6);
                        let lo_c = select(ch.window_low, 1.0 - (ch.window_low + span_c), inv_c);
                        let cur_mip = max(read_mip16(c, mip0, mip1, mip2, mip3), lo_c);
                        let best_brick = select(b_max, 1.0 - b_min, inv_c);
                        if best_brick <= cur_mip {{
                            continue;
                        }}
                    }} else if ch.mode == 1u {{
                        if (ch.flags & 2u) == 0u && b_max <= ch.window_low {{
                            continue;
                        }}
                    }} else {{
                        let iso_code = (iso_state >> (c * 2u)) & 3u;
                        if entry.flags != 3u && b_max < ch.iso_low && (iso_code == 0u || iso_code == 1u) {{
                            iso_state = set_iso_code(iso_state, c, 1u);
                            continue;
                        }}
                        if entry.flags != 3u && b_min > ch.iso_high && (iso_code == 0u || iso_code == 3u) {{
                            iso_state = set_iso_code(iso_state, c, 3u);
                            continue;
                        }}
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

            for (var c: u32 = 0u; c < channel_count; c = c + 1u) {{
                let packed = read_brk16(c, brk0, brk1, brk2, brk3);
                let fl = packed >> 30u;
                if fl == 0u {{
                    continue;
                }}
                let ch = channels[c];
{sample_packed}
                if ch.mode == 0u {{
                    let inv_c = (ch.flags & 2u) != 0u;
                    let lin = select(raw_norm, 1.0 - raw_norm, inv_c);
                    let prev_mip = read_mip16(c, mip0, mip1, mip2, mip3);
                    if lin > prev_mip {{
                        if c < 4u {{
                            mip0 = write_f4(mip0, c, lin);
                        }} else if c < 8u {{
                            mip1 = write_f4(mip1, c - 4u, lin);
                        }} else if c < 12u {{
                            mip2 = write_f4(mip2, c - 8u, lin);
                        }} else {{
                            mip3 = write_f4(mip3, c - 12u, lin);
                        }}
                        let span_c = max(ch.window_high - ch.window_low, 1e-6);
                        let sat_c = select(ch.window_low + span_c, 1.0 - ch.window_low, inv_c);
                        if lin >= sat_c {{
                            mip_remaining_mask = mip_remaining_mask & ~(1u << c);
                        }}
                    }}
                }} else if ch.mode == 1u {{
                    let mapped = map_intensity(raw_norm, ch);
                    if mapped > 0.0 && dvr_trans > 0.005 {{
                        let sigma = mapped * ch.dvr_density * ch.opacity;
                        dvr_step_rgb = dvr_step_rgb + shade_channel(mapped, ch) * sigma;
                        dvr_step_sigma = dvr_step_sigma + sigma;
                    }}
                }} else {{
                    let side = iso_side(raw_norm, ch);
                    let prev_code = (iso_state >> (c * 2u)) & 3u;
                    let prev_side = i32(prev_code) - 2;
                    let crossed = side == 0 || (prev_code != 0u && prev_side * side < 0);
                    if crossed {{
{iso_shade}
                        hit_opaque = true;
                        break;
                    }}
                    iso_state = set_iso_code(iso_state, c, u32(side + 2));
                }}
            }}

            if hit_opaque {{
                break;
            }}

            if !any_dvr_or_iso && mip_remaining_mask == 0u && label_u.params.x == 0u {{
                break;
            }}

            if dvr_step_sigma > 0.0 {{
                let alpha = 1.0 - exp(-dvr_step_sigma * dt * vox_per_unit);
                let step_col = dvr_step_rgb / dvr_step_sigma;
                dvr_rgb = dvr_rgb + dvr_trans * alpha * step_col;
                dvr_trans = dvr_trans * (1.0 - alpha);
                if !any_mip_or_iso && dvr_trans <= 0.005 {{
                    break;
                }}
            }}
        }}

        t = t + dt;
        if t > t_exit {{
            break;
        }}
    }}

    var mip_rgb = vec3<f32>(0.0);
    for (var c: u32 = 0u; c < channel_count; c = c + 1u) {{
        let ch = channels[c];
        let best_lin = read_mip16(c, mip0, mip1, mip2, mip3);
        if (ch.flags & 1u) != 0u && ch.mode == 0u && best_lin >= 0.0 {{
            let raw_final = select(best_lin, 1.0 - best_lin, (ch.flags & 2u) != 0u);
            let m = map_intensity(raw_final, ch);
            if m > 0.0 {{
                mip_rgb = mip_rgb + shade_channel(m, ch) * ch.opacity;
            }}
        }}
    }}
    let has_geom = geom_depth < 0.999999;
    let bg_rgb = select(u.bg_linear.rgb, vec3<f32>(0.0), passthrough);
    let geom_or_bg = select(bg_rgb, geom_rgba.rgb, has_geom);
    let behind_rgb = select(geom_or_bg, opaque_rgb, hit_opaque);
    let has_mip = clamp(max(mip_rgb.r, max(mip_rgb.g, mip_rgb.b)), 0.0, 1.0);
    let label_comp = mix(opaque_rgb, mix(mip_rgb, opaque_rgb, label_u.opacity.x), has_mip);
    let final_linear = select(
        dvr_rgb + dvr_trans * behind_rgb + mip_rgb,
        dvr_rgb + dvr_trans * label_comp,
        hit_is_label
    );
    let dvr_a = clamp(1.0 - dvr_trans, 0.0, 1.0);
    let out_alpha = select(1.0, select(dvr_a, 1.0, hit_is_label || hit_opaque || has_geom), passthrough);
    return vec4<f32>(linear_to_srgb(clamp(final_linear, vec3<f32>(0.0), vec3<f32>(1.0))), out_alpha);
"#
    )
}
