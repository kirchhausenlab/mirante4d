use super::volume::VolumeChTier;
use super::volume_snippets::{
    deferred_label_shade_wgsl, empty_brick_skip_wgsl, iso_surface_shade_wgsl,
    label_brick_lookup_wgsl, label_decls_wgsl, label_step_check_wgsl, one_ch_brick_entry_wgsl,
    one_ch_brick_steps_setup_wgsl, ray_step_coords_wgsl, sample_packed_brick_wgsl,
    scalar_brick_lookup_wgsl, tier_brick_vars,
};

fn deferred_iso_shade_wgsl() -> String {
    let iso_shade = iso_surface_shade_wgsl("hit_t", "hit_prev_code");
    format!(
        r#"
    if hit_opaque && !hit_is_label {{
        let ch = channels[hit_ch];
        let prev_side = i32(hit_prev_code) - 2;
{iso_shade}
    }}
"#
    )
}

pub(crate) fn all_iso_one_body_wgsl(hardware_filterable: bool) -> String {
    let brick_entry = one_ch_brick_entry_wgsl();
    let scalar_lookup = scalar_brick_lookup_wgsl("ch0");
    let steps_setup = one_ch_brick_steps_setup_wgsl();
    let label_shade = deferred_label_shade_wgsl();
    let iso_shade = deferred_iso_shade_wgsl();
    let fast_unlabeled_loop = if hardware_filterable {
        r#"
                let uvw0 = b_org + sv0 * inv_page_texels;
                let duvw = dsv * inv_page_texels;
                if trilinear != 0u {
                    for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                        let uvw = uvw0 + f32(i) * duvw;
                        let raw_norm = sample_page_linear(b_page, uvw);
                        let side = iso_side(raw_norm, ch0);
                        let prev_side = i32(iso_code) - 2;
                        if side == 0 || (iso_code != 0u && prev_side * side < 0) {
                            hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                            hit_prev_code = iso_code;
                            hit_opaque = true;
                            break;
                        }
                        iso_code = u32(side + 2);
                    }
                } else {
                    for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                        let uvw = uvw0 + f32(i) * duvw;
                        let raw_norm = sample_page_nearest(b_page, uvw);
                        let side = iso_side(raw_norm, ch0);
                        let prev_side = i32(iso_code) - 2;
                        if side == 0 || (iso_code != 0u && prev_side * side < 0) {
                            hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                            hit_prev_code = iso_code;
                            hit_opaque = true;
                            break;
                        }
                        iso_code = u32(side + 2);
                    }
                }
"#
    } else {
        r#"
                for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                    let sv = sv0 + f32(i) * dsv;
                    let raw_norm = sample_brick_precomp(b_page, b_org, sv, u.page_texels.xyz, inv_page_texels, trilinear);
                    let side = iso_side(raw_norm, ch0);
                    let prev_side = i32(iso_code) - 2;
                    if side == 0 || (iso_code != 0u && prev_side * side < 0) {
                        hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                        hit_prev_code = iso_code;
                        hit_opaque = true;
                        break;
                    }
                    iso_code = u32(side + 2);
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
                            iso_code = 0u;
                            continue;
                        }
                        let uvw = uvw0 + f32(i) * duvw;
                        let raw_norm = sample_page_linear(b_page, uvw);
                        let side = iso_side(raw_norm, ch0);
                        let prev_side = i32(iso_code) - 2;
                        if side == 0 || (iso_code != 0u && prev_side * side < 0) {
                            hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                            hit_prev_code = iso_code;
                            hit_opaque = true;
                            break;
                        }
                        iso_code = u32(side + 2);
                    }
                } else {
                    for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                        let sv = sv0 + f32(i) * dsv;
                        let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                        if !is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z) {
                            iso_code = 0u;
                            continue;
                        }
                        let uvw = uvw0 + f32(i) * duvw;
                        let raw_norm = sample_page_nearest(b_page, uvw);
                        let side = iso_side(raw_norm, ch0);
                        let prev_side = i32(iso_code) - 2;
                        if side == 0 || (iso_code != 0u && prev_side * side < 0) {
                            hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                            hit_prev_code = iso_code;
                            hit_opaque = true;
                            break;
                        }
                        iso_code = u32(side + 2);
                    }
                }
"#
    } else {
        r#"
                for (var i: u32 = 0u; i < n_steps; i = i + 1u) {
                    let sv = sv0 + f32(i) * dsv;
                    let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                    if !is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z) {
                        iso_code = 0u;
                        continue;
                    }
                    let raw_norm = sample_brick_precomp(b_page, b_org, sv, u.page_texels.xyz, inv_page_texels, trilinear);
                    let side = iso_side(raw_norm, ch0);
                    let prev_side = i32(iso_code) - 2;
                    if side == 0 || (iso_code != 0u && prev_side * side < 0) {
                        hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                        hit_prev_code = iso_code;
                        hit_opaque = true;
                        break;
                    }
                    iso_code = u32(side + 2);
                }
"#
    };

    let labeled_init = if hardware_filterable {
        "let uvw0 = b_org + sv0 * inv_page_texels;\n                let duvw = dsv * inv_page_texels;"
    } else {
        ""
    };

    let labeled_sample_expr = if hardware_filterable {
        r#"
                    if b_ch_active {
                        var sample_ok = true;
                        var raw_norm = b_const_val;
                        if !b_const {
                            if b_mask_base != 0u {
                                let sv = sv0 + f32(i) * dsv;
                                let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                                sample_ok = is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z);
                            }
                            if sample_ok {
                                let uvw = uvw0 + f32(i) * duvw;
                                if trilinear != 0u {
                                    raw_norm = sample_page_linear(b_page, uvw);
                                } else {
                                    raw_norm = sample_page_nearest(b_page, uvw);
                                }
                            }
                        }
                        if sample_ok {
                            let side = iso_side(raw_norm, ch0);
                            let prev_side = i32(iso_code) - 2;
                            if side == 0 || (iso_code != 0u && prev_side * side < 0) {
                                hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                                hit_prev_code = iso_code;
                                hit_opaque = true;
                                break;
                            }
                            iso_code = u32(side + 2);
                        } else {
                            iso_code = 0u;
                        }
                    }
"#
    } else {
        r#"
                    if b_ch_active {
                        var sample_ok = true;
                        var raw_norm = b_const_val;
                        if !b_const {
                            let sv = sv0 + f32(i) * dsv;
                            if b_mask_base != 0u {
                                let mlv = vec3<u32>(clamp(vec3<i32>(floor(sv)), vec3<i32>(0), vec3<i32>(63)));
                                sample_ok = is_mask_valid(b_mask_base, mlv.x, mlv.y, mlv.z);
                            }
                            if sample_ok {
                                raw_norm = sample_brick_precomp(b_page, b_org, sv, u.page_texels.xyz, inv_page_texels, trilinear);
                            }
                        }
                        if sample_ok {
                            let side = iso_side(raw_norm, ch0);
                            let prev_side = i32(iso_code) - 2;
                            if side == 0 || (iso_code != 0u && prev_side * side < 0) {
                                hit_t = clamp(sample_t + f32(i) * dt, t_enter, t_exit);
                                hit_prev_code = iso_code;
                                hit_opaque = true;
                                break;
                            }
                            iso_code = u32(side + 2);
                        } else {
                            iso_code = 0u;
                        }
                    }
"#
    };

    format!(
        r#"
    let ch0 = channels[0];
    let ch0_vis = channel_count > 0u && (ch0.flags & 1u) != 0u;
    var iso_code = 0u;
    let label_lod = label_u.params.w;
    var hit_opaque = false;
    var hit_is_label = false;
    var hit_t = 0.0;
    var hit_lbl = 0u;
    var hit_ch = 0u;
    var hit_prev_code = 0u;
    var opaque_rgb = vec3<f32>(0.0);
    let dv_step = dir_vox * dt;

    var t = t_enter + 0.5 * dt + ray_offset;
    var step: u32 = 0u;
    while step < actual_steps && t <= t_exit {{
{brick_entry}
        var b_ch_active = false;
        var b_const = false;
        var b_const_val = 0.0;
        var b_page = 0u;
        var b_flod = target_lod;
        var b_org = vec3<f32>(0.0);
        var b_mask_base = 0u;
        if ch0_vis {{
{scalar_lookup}
            if entry.flags != 0u && entry.flags != 4u {{
                let b_max = f32(entry.min_max >> 16u) * max_val_inv;
                let b_min = f32(entry.min_max & 0xFFFFu) * max_val_inv;
                if entry.flags != 3u && b_max < ch0.iso_low && (iso_code == 0u || iso_code == 1u) {{
                    iso_code = 1u;
                }} else if entry.flags != 3u && b_min > ch0.iso_high && (iso_code == 0u || iso_code == 3u) {{
                    iso_code = 3u;
                }} else {{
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
                        b_const_val = b_min;
                    }}
                }}
            }} else {{
                iso_code = 0u;
            }}
        }}

        if !brick_any_active {{
            let skip_t = max(brick_span_t + 1e-4 * dt, dt);
            t = t + skip_t;
            step = step + 1u;
            continue;
        }}

        if !brick_has_label && b_const {{
            let side = iso_side(b_const_val, ch0);
            let prev_side = i32(iso_code) - 2;
            if side == 0 || (iso_code != 0u && prev_side * side < 0) {{
                hit_t = sample_t;
                hit_prev_code = iso_code;
                hit_opaque = true;
                break;
            }}
            iso_code = u32(side + 2);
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
            if hit_opaque {{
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
                        hit_opaque = true;
                        hit_is_label = true;
                        break;
                    }}
                }}
                {labeled_sample_expr}
                lv = lv + dv_step;
            }}
            if hit_opaque {{
                break;
            }}
        }}

        t = t + f32(n_steps) * dt;
        step = step + n_steps;
    }}

{label_shade}
{iso_shade}

    let has_geom = geom_depth < 0.999999;
    let bg_rgb = select(u.bg_linear.rgb, vec3<f32>(0.0), passthrough);
    let geom_or_bg = select(bg_rgb, geom_rgba.rgb, has_geom);
    let final_linear = select(geom_or_bg, opaque_rgb, hit_opaque);
    let out_alpha = select(1.0, select(0.0, 1.0, hit_opaque || has_geom), passthrough);
    return vec4<f32>(linear_to_srgb(clamp(final_linear, vec3<f32>(0.0), vec3<f32>(1.0))), out_alpha);
"#
    )
}

pub(crate) fn all_iso_body_wgsl(tier: VolumeChTier) -> String {
    let tv = tier_brick_vars(tier == VolumeChTier::One);
    let step_coords = ray_step_coords_wgsl();
    let lbl_decls = label_decls_wgsl(false);
    let lbl_lookup = label_brick_lookup_wgsl();
    let scalar_lookup = scalar_brick_lookup_wgsl("ch");
    let skip_empty = empty_brick_skip_wgsl();
    let lbl_step = label_step_check_wgsl(false);
    let sample_packed =
        sample_packed_brick_wgsl(tv.sample_brk, "iso_state = set_iso_code(iso_state, c, 0u);");
    let iso_shade = iso_surface_shade_wgsl("sample_t", "prev_code");
    let brk_decls = tv.decls;
    let brk_reset = tv.reset;
    let read_brk = tv.read;
    let write_brk = tv.write;
    let set_org = tv.set_org;
    let ch_loop = tv.ch_loop;

    format!(
        r#"
{brk_decls}
    var iso_state = 0u;
    var cached_brick = vec3<i32>(-1, -1, -1);
    var brick_any_active = false;
    var hit_opaque = false;
    var opaque_rgb = vec3<f32>(0.0);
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

                {ch_loop}
                    let ch = channels[c];
                    if (ch.flags & 1u) == 0u {{
                        continue;
                    }}
{scalar_lookup}
                    if entry.flags == 0u || entry.flags == 4u {{
                        iso_state = set_iso_code(iso_state, c, 0u);
                        continue;
                    }}
                    let b_max = f32(entry.min_max >> 16u) * max_val_inv;
                    let b_min = f32(entry.min_max & 0xFFFFu) * max_val_inv;
                    let iso_code = (iso_state >> (c * 2u)) & 3u;
                    if entry.flags != 3u && b_max < ch.iso_low && (iso_code == 0u || iso_code == 1u) {{
                        iso_state = set_iso_code(iso_state, c, 1u);
                        continue;
                    }}
                    if entry.flags != 3u && b_min > ch.iso_high && (iso_code == 0u || iso_code == 3u) {{
                        iso_state = set_iso_code(iso_state, c, 3u);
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

            {ch_loop}
                let packed = {read_brk};
                let fl = packed >> 30u;
                if fl == 0u {{
                    continue;
                }}
                let ch = channels[c];
{sample_packed}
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

            if hit_opaque {{
                break;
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
    let final_linear = select(geom_or_bg, opaque_rgb, hit_opaque);
    let out_alpha = select(1.0, select(0.0, 1.0, hit_opaque || has_geom), passthrough);
    return vec4<f32>(linear_to_srgb(clamp(final_linear, vec3<f32>(0.0), vec3<f32>(1.0))), out_alpha);
"#
    )
}
