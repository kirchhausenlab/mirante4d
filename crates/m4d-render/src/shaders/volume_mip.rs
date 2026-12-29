use super::volume_snippets::{
    deferred_label_shade_wgsl, empty_brick_skip_wgsl, label_brick_lookup_wgsl, label_decls_wgsl,
    label_step_check_wgsl, one_ch_brick_entry_wgsl, one_ch_brick_steps_setup_wgsl,
    ray_step_coords_wgsl, sample_packed_brick_wgsl, scalar_brick_lookup_wgsl, tier_brick_vars,
};

pub(crate) fn all_mip_one_body_wgsl(hardware_filterable: bool) -> String {
    let brick_entry = one_ch_brick_entry_wgsl();
    let scalar_lookup = scalar_brick_lookup_wgsl("ch0");
    let steps_setup = one_ch_brick_steps_setup_wgsl();
    let label_shade = deferred_label_shade_wgsl();
    let fast_unlabeled_loop = if hardware_filterable {
        r#"
                let uvw0 = b_org + sv0 * inv_page_texels;
                let duvw = dsv * inv_page_texels;
                if trilinear != 0u {
                    for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                        let uvw = uvw0 + f32(i) * duvw;
                        let raw_n = sample_page_linear(b_page, uvw);
                        let lin = select(raw_n, 1.0 - raw_n, inv0);
                        if lin > best_lin {
                            best_lin = lin;
                            hit_any = true;
                        }
                    }
                } else {
                    for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                        let uvw = uvw0 + f32(i) * duvw;
                        let raw_n = sample_page_nearest(b_page, uvw);
                        let lin = select(raw_n, 1.0 - raw_n, inv0);
                        if lin > best_lin {
                            best_lin = lin;
                            hit_any = true;
                        }
                    }
                }
"#
    } else {
        r#"
                for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                    let sv = sv0 + f32(i) * dsv;
                    let raw_n = sample_brick_precomp(b_page, b_org, sv, u.page_texels.xyz, inv_page_texels, trilinear);
                    let lin = select(raw_n, 1.0 - raw_n, inv0);
                    if lin > best_lin {
                        best_lin = lin;
                        hit_any = true;
                    }
                }
"#
    };

    let masked_unlabeled_loop = if hardware_filterable {
        r#"
                let uvw0 = b_org + sv0 * inv_page_texels;
                let duvw = dsv * inv_page_texels;
                if trilinear != 0u {
                    for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                        let sv = sv0 + f32(i) * dsv;
                        let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                        if !is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z) {
                            continue;
                        }
                        let uvw = uvw0 + f32(i) * duvw;
                        let raw_n = sample_page_linear(b_page, uvw);
                        let lin = select(raw_n, 1.0 - raw_n, inv0);
                        if lin > best_lin {
                            best_lin = lin;
                            hit_any = true;
                        }
                    }
                } else {
                    for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                        let sv = sv0 + f32(i) * dsv;
                        let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                        if !is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z) {
                            continue;
                        }
                        let uvw = uvw0 + f32(i) * duvw;
                        let raw_n = sample_page_nearest(b_page, uvw);
                        let lin = select(raw_n, 1.0 - raw_n, inv0);
                        if lin > best_lin {
                            best_lin = lin;
                            hit_any = true;
                        }
                    }
                }
"#
    } else {
        r#"
                for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                    let sv = sv0 + f32(i) * dsv;
                    let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                    if !is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z) {
                        continue;
                    }
                    let raw_n = sample_brick_precomp(b_page, b_org, sv, u.page_texels.xyz, inv_page_texels, trilinear);
                    let lin = select(raw_n, 1.0 - raw_n, inv0);
                    if lin > best_lin {
                        best_lin = lin;
                        hit_any = true;
                    }
                }
"#
    };

    let labeled_sample_expr = if hardware_filterable {
        r#"
                    if b_ch_active {
                        var sample_ok = true;
                        var lin = b_const_lin;
                        if !b_const {
                            if b_mask_base != 0u {
                                let sv = sv0 + f32(i) * dsv;
                                let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                                sample_ok = is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z);
                            }
                            if sample_ok {
                                let uvw = uvw0 + f32(i) * duvw;
                                var raw_n = 0.0;
                                if trilinear != 0u {
                                    raw_n = sample_page_linear(b_page, uvw);
                                } else {
                                    raw_n = sample_page_nearest(b_page, uvw);
                                }
                                lin = select(raw_n, 1.0 - raw_n, inv0);
                            }
                        }
                        if sample_ok && lin > best_lin {
                            best_lin = lin;
                            hit_any = true;
                        }
                    }
"#
    } else {
        r#"
                    if b_ch_active {
                        var sample_ok = true;
                        var lin = b_const_lin;
                        if !b_const {
                            let sv = sv0 + f32(i) * dsv;
                            if b_mask_base != 0u {
                                let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                                sample_ok = is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z);
                            }
                            if sample_ok {
                                let raw_n = sample_brick_precomp(b_page, b_org, sv, u.page_texels.xyz, inv_page_texels, trilinear);
                                lin = select(raw_n, 1.0 - raw_n, inv0);
                            }
                        }
                        if sample_ok && lin > best_lin {
                            best_lin = lin;
                            hit_any = true;
                        }
                    }
"#
    };

    let labeled_init = if hardware_filterable {
        "let uvw0 = b_org + sv0 * inv_page_texels;\n                let duvw = dsv * inv_page_texels;"
    } else {
        ""
    };

    format!(
        r#"
    let ch0 = channels[0];
    let ch0_vis = channel_count > 0u && (ch0.flags & 1u) != 0u;
    let inv0 = (ch0.flags & 2u) != 0u;
    let span0 = max(ch0.window_high - ch0.window_low, 1e-6);
    let lo0 = select(ch0.window_low, 1.0 - (ch0.window_low + span0), inv0);
    let sat0 = select(ch0.window_low + span0, 1.0 - ch0.window_low, inv0);
    var best_lin = lo0;
    var hit_any = false;
    let label_lod = label_u.params.w;
    var hit_is_label = false;
    var hit_t = 0.0;
    var hit_lbl = 0u;
    var opaque_rgb = vec3<f32>(0.0);
    let dv_step = dir_vox * dt;

    var t = t_enter + 0.5 * dt + ray_offset;
    var step: u32 = 0u;
    while step < actual_steps && t <= t_exit {{
{brick_entry}
        var b_ch_active = false;
        var b_const = false;
        var b_const_lin = 0.0;
        var b_page = 0u;
        var b_flod = target_lod;
        var b_org = vec3<f32>(0.0);
        var b_mask_base = 0u;
        if ch0_vis {{
{scalar_lookup}
            if entry.flags != 0u && entry.flags != 4u {{
                let b_max = f32(entry.min_max >> 16u) * max_val_inv;
                let b_min = f32(entry.min_max & 0xFFFFu) * max_val_inv;
                let b_best = select(b_max, 1.0 - b_min, inv0);
                if b_best > best_lin || (!hit_any && b_best >= lo0) {{
                    b_ch_active = true;
                    brick_any_active = true;
                    b_flod = found_lod;
                    if entry.flags == 1u || entry.flags == 3u {{
                        b_page = (entry.page_slot >> 24u) & 7u;
                        let slot = entry.page_slot & 0x007FFFFFu;
                        b_org = brick_origin_precomp(slot, u.page_slots.xyz, inv_page_texels);
                        if entry.flags == 3u {{
                            b_mask_base = mask_base_for_slot(b_page, slot, u.page_slots.xyz);
                        }}
                    }} else {{
                        b_const = true;
                        b_const_lin = select(b_min, 1.0 - b_min, inv0);
                    }}
                }}
            }}
        }}

        if !brick_any_active {{
            let skip_t = max(brick_span_t + 1e-4 * dt, dt);
            t = t + skip_t;
            step = step + 1u;
            continue;
        }}

        if !brick_has_label && b_const {{
            if b_const_lin > best_lin {{
                best_lin = b_const_lin;
                hit_any = true;
                if label_u.params.x == 0u && best_lin >= sat0 {{
                    break;
                }}
            }}
            let skip_t = max(brick_span_t + 1e-4 * dt, dt);
            t = t + skip_t;
            step = step + 1u;
            continue;
        }}

{steps_setup}

        if !brick_has_label {{
            if b_mask_base == 0u {{
                {fast_unlabeled_loop}
            }} else {{
                {masked_unlabeled_loop}
            }}
            if label_u.params.x == 0u && hit_any && best_lin >= sat0 {{
                break;
            }}
        }} else {{
            let b_base_vu = vec3<u32>(bx * 64u, by * 64u, bz * 64u);
            var lv = local_v;
            {labeled_init}
            for (var i: u32 = 0u; i < n_steps; i = i + 1u) {{
                let lv_i = vec3<u32>(clamp(vec3<i32>(floor(lv)), vec3<i32>(0), vec3<i32>(63)));
                var lvu = b_base_vu + lv_i;
                if label_lod != target_lod {{
                    lvu = lvu / u.level_rel_scale[label_lod].xyz;
                }}
                let lbl = load_label_from_slot(brick_lbl_page, brick_lbl_slot, lvu.x % 64u, lvu.y % 64u, lvu.z % 64u);
                if lbl != 0u {{
                    let pal = label_palette[lbl];
                    if pal.a > 0.0 {{
                        hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                        hit_lbl = lbl;
                        hit_is_label = true;
                        break;
                    }}
                }}
                {labeled_sample_expr}
                lv = lv + dv_step;
            }}
            if hit_is_label {{
                break;
            }}
        }}

        t = t + f32(n_steps) * dt;
        step = step + n_steps;
    }}

{label_shade}

    var mip_rgb = vec3<f32>(0.0);
    if hit_any {{
        let raw_final = select(best_lin, 1.0 - best_lin, inv0);
        let m = map_intensity(raw_final, ch0);
        if m > 0.0 {{
            mip_rgb = shade_channel(m, ch0) * ch0.opacity;
        }}
    }}
    let has_geom = geom_depth < 0.999999;
    let bg_rgb = select(u.bg_linear.rgb, vec3<f32>(0.0), passthrough);
    let behind_rgb = select(bg_rgb, geom_rgba.rgb, has_geom);
    let has_mip = clamp(max(mip_rgb.r, max(mip_rgb.g, mip_rgb.b)), 0.0, 1.0);
    let label_comp = mix(opaque_rgb, mix(mip_rgb, opaque_rgb, label_u.opacity.x), has_mip);
    let final_linear = select(behind_rgb + mip_rgb, label_comp, hit_is_label);
    let out_alpha = select(1.0, select(0.0, 1.0, hit_is_label || has_geom), passthrough);
    return vec4<f32>(linear_to_srgb(clamp(final_linear, vec3<f32>(0.0), vec3<f32>(1.0))), out_alpha);
"#
    )
}

pub(crate) fn all_mip_multi_body_wgsl() -> String {
    let tv = tier_brick_vars(false);
    let step_coords = ray_step_coords_wgsl();
    let lbl_decls = label_decls_wgsl(true);
    let lbl_lookup = label_brick_lookup_wgsl();
    let scalar_lookup = scalar_brick_lookup_wgsl("ch");
    let skip_empty = empty_brick_skip_wgsl();
    let lbl_step = label_step_check_wgsl(true);
    let sample_packed = sample_packed_brick_wgsl(tv.sample_brk, "");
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
    var mip_remaining_mask = 0u;

    for (var c: u32 = 0u; c < channel_count; c = c + 1u) {{
        let ch = channels[c];
        if (ch.flags & 1u) != 0u {{
            mip_remaining_mask = mip_remaining_mask | (1u << c);
        }}
    }}

    var cached_brick = vec3<i32>(-1, -1, -1);
    var brick_any_active = false;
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
                        continue;
                    }}
                    let b_max = f32(entry.min_max >> 16u) * max_val_inv;
                    let b_min = f32(entry.min_max & 0xFFFFu) * max_val_inv;
                    let inv_c = (ch.flags & 2u) != 0u;
                    let span_c = max(ch.window_high - ch.window_low, 1e-6);
                    let lo_c = select(ch.window_low, 1.0 - (ch.window_low + span_c), inv_c);
                    let cur_mip = max(read_mip16(c, mip0, mip1, mip2, mip3), lo_c);
                    let best_brick = select(b_max, 1.0 - b_min, inv_c);
                    if best_brick <= cur_mip {{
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

            for (var c: u32 = 0u; c < channel_count; c = c + 1u) {{
                let packed = read_brk16(c, brk0, brk1, brk2, brk3);
                let fl = packed >> 30u;
                if fl == 0u {{
                    continue;
                }}
                let ch = channels[c];
{sample_packed}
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
            }}

            if mip_remaining_mask == 0u && label_u.params.x == 0u {{
                break;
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
        if (ch.flags & 1u) != 0u && best_lin >= 0.0 {{
            let raw_final = select(best_lin, 1.0 - best_lin, (ch.flags & 2u) != 0u);
            let m = map_intensity(raw_final, ch);
            if m > 0.0 {{
                mip_rgb = mip_rgb + shade_channel(m, ch) * ch.opacity;
            }}
        }}
    }}
    let has_geom = geom_depth < 0.999999;
    let bg_rgb = select(u.bg_linear.rgb, vec3<f32>(0.0), passthrough);
    let behind_rgb = select(bg_rgb, geom_rgba.rgb, has_geom);
    let has_mip = clamp(max(mip_rgb.r, max(mip_rgb.g, mip_rgb.b)), 0.0, 1.0);
    let label_comp = mix(opaque_rgb, mix(mip_rgb, opaque_rgb, label_u.opacity.x), has_mip);
    let final_linear = select(behind_rgb + mip_rgb, label_comp, hit_is_label);
    let out_alpha = select(1.0, select(0.0, 1.0, hit_is_label || has_geom), passthrough);
    return vec4<f32>(linear_to_srgb(clamp(final_linear, vec3<f32>(0.0), vec3<f32>(1.0))), out_alpha);
"#
    )
}
