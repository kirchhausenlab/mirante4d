pub(crate) struct TierBrickVars {
    pub decls: &'static str,
    pub reset: &'static str,
    pub read: &'static str,
    pub write: &'static str,
    pub set_org: &'static str,
    pub sample_brk: &'static str,
    pub ch_loop: &'static str,
}

pub(crate) fn tier_brick_vars(is_one: bool) -> TierBrickVars {
    if is_one {
        TierBrickVars {
            decls: "    var brk0 = 0u;\n    var brk_org0 = vec3<f32>(0.0);",
            reset: "brk0 = 0u;",
            read: "brk0",
            write: "brk0 = packed;",
            set_org: "brk_org0 = brick_origin_precomp(slot, u.page_slots.xyz, inv_page_texels);",
            sample_brk: "raw_norm = sample_brick_precomp(page, brk_org0, sample_local_v, u.page_texels.xyz, inv_page_texels, trilinear);",
            ch_loop: "for (var c: u32 = 0u; c < 1u; c = c + 1u) { if channel_count == 0u { break; }",
        }
    } else {
        TierBrickVars {
            decls: "    var brk0 = vec4<u32>(0u);\n    var brk1 = vec4<u32>(0u);\n    var brk2 = vec4<u32>(0u);\n    var brk3 = vec4<u32>(0u);\n    var brk_org0 = vec3<f32>(0.0);\n    var brk_org1 = vec3<f32>(0.0);\n    var brk_org2 = vec3<f32>(0.0);\n    var brk_org3 = vec3<f32>(0.0);",
            reset: "brk0 = vec4<u32>(0u); if channel_count > 4u { brk1 = vec4<u32>(0u); brk2 = vec4<u32>(0u); brk3 = vec4<u32>(0u); }",
            read: "read_brk16(c, brk0, brk1, brk2, brk3)",
            write: "if c < 4u { brk0 = write_u4(brk0, c, packed); } else if c < 8u { brk1 = write_u4(brk1, c - 4u, packed); } else if c < 12u { brk2 = write_u4(brk2, c - 8u, packed); } else { brk3 = write_u4(brk3, c - 12u, packed); }",
            set_org: "if c < 4u { let org = brick_origin_precomp(slot, u.page_slots.xyz, inv_page_texels); if c == 0u { brk_org0 = org; } else if c == 1u { brk_org1 = org; } else if c == 2u { brk_org2 = org; } else { brk_org3 = org; } }",
            sample_brk: "if c < 4u { var org = brk_org0; if c == 1u { org = brk_org1; } else if c == 2u { org = brk_org2; } else if c == 3u { org = brk_org3; } raw_norm = sample_brick_precomp(page, org, sample_local_v, u.page_texels.xyz, inv_page_texels, trilinear); } else { let slot = packed & 0x007FFFFFu; raw_norm = sample_brick(page, slot, sample_local_v, u.page_slots.xyz, u.page_texels.xyz, trilinear); }",
            ch_loop: "for (var c: u32 = 0u; c < channel_count; c = c + 1u) {",
        }
    }
}

pub(crate) fn label_decls_wgsl(with_hit_is_label: bool) -> &'static str {
    if with_hit_is_label {
        r#"
    var brick_has_label = false;
    var brick_lbl_page = 0u;
    var brick_lbl_slot = 0u;
    let label_lod = label_u.params.w;
    var hit_opaque = false;
    var hit_is_label = false;
    var opaque_rgb = vec3<f32>(0.0);
"#
    } else {
        r#"
    var brick_has_label = false;
    var brick_lbl_page = 0u;
    var brick_lbl_slot = 0u;
    let label_lod = label_u.params.w;
"#
    }
}

pub(crate) fn label_brick_lookup_wgsl() -> &'static str {
    r#"
                if label_u.params.x != 0u {
                    let r = u.level_rel_scale[label_lod].xyz;
                    let fvi = vu / r;
                    let lbl_packed = lookup_label_fast(fvi.x / 64u, fvi.y / 64u, fvi.z / 64u, label_lod);
                    if lbl_packed != 0u {
                        brick_has_label = true;
                        brick_lbl_page = (lbl_packed >> 24u) & 7u;
                        brick_lbl_slot = lbl_packed & 0x00FFFFFFu;
                        brick_any_active = true;
                    }
                }
"#
}

pub(crate) fn label_surface_shade_wgsl(t_var: &str, lbl_var: &str) -> String {
    format!(
        r#"
                        var t_lo = max(t_enter, {t_var} - dt);
                        var t_hi = {t_var};
                        for (var iter: u32 = 0u; iter < 4u; iter = iter + 1u) {{
                            let tm = 0.5 * (t_lo + t_hi);
                            if sample_label_at_rel(ro + rd * tm, label_lod) == {lbl_var} {{
                                t_hi = tm;
                            }} else {{
                                t_lo = tm;
                            }}
                        }}
                        let p_hit = ro + rd * t_hi;
                        var n = -rd;
                        if clipped_entry && ({t_var} - t_enter) <= dt * 1.05 {{
                            let cn = normalize(u.clip_plane_rel.xyz);
                            n = select(cn, -cn, dot(cn, -rd) < 0.0);
                        }} else {{
                            let h_step = vec3<f32>(u.level_rel_scale[label_lod].xyz) * 0.5 / u.inv_level_spacing.xyz;
                            let gx = f32(sample_label_at_rel(p_hit - vec3<f32>(h_step.x, 0.0, 0.0), label_lod) == {lbl_var})
                                   - f32(sample_label_at_rel(p_hit + vec3<f32>(h_step.x, 0.0, 0.0), label_lod) == {lbl_var});
                            let gy = f32(sample_label_at_rel(p_hit - vec3<f32>(0.0, h_step.y, 0.0), label_lod) == {lbl_var})
                                   - f32(sample_label_at_rel(p_hit + vec3<f32>(0.0, h_step.y, 0.0), label_lod) == {lbl_var});
                            let gz = f32(sample_label_at_rel(p_hit - vec3<f32>(0.0, 0.0, h_step.z), label_lod) == {lbl_var})
                                   - f32(sample_label_at_rel(p_hit + vec3<f32>(0.0, 0.0, h_step.z), label_lod) == {lbl_var});
                            let grad = vec3<f32>(gx, gy, gz) * u.inv_level_spacing.xyz / vec3<f32>(u.level_rel_scale[label_lod].xyz);
                            let glen = length(grad);
                            if glen > 1e-6 {{
                                n = grad / glen;
                                if dot(n, -rd) < 0.0 {{
                                    n = -n;
                                }}
                            }}
                        }}
                        let ldir = normalize(u.light_dir.xyz);
                        let diff = max(dot(n, ldir), 0.0);
                        let hv = ldir - rd;
                        let hv_len = length(hv);
                        let half_v = select(n, hv / max(hv_len, 1e-5), hv_len > 1e-5);
                        let spec = select(0.0, pow(max(dot(n, half_v), 0.0), 40.0), diff > 0.0 && hv_len > 1e-5);
                        opaque_rgb = pal.rgb * (u.light_params.x + u.light_params.y * diff) + vec3<f32>(u.light_params.z * spec);
"#
    )
}

pub(crate) fn label_step_check_wgsl(set_hit_is_label: bool) -> String {
    let shade = label_surface_shade_wgsl("sample_t", "lbl");
    let flag = if set_hit_is_label {
        "                        hit_is_label = true;"
    } else {
        ""
    };
    format!(
        r#"
            if brick_has_label {{
                var lvu = vu;
                if label_lod != target_lod {{
                    lvu = vu / u.level_rel_scale[label_lod].xyz;
                }}
                let lbl = load_label_from_slot(
                    brick_lbl_page,
                    brick_lbl_slot,
                    lvu.x % 64u,
                    lvu.y % 64u,
                    lvu.z % 64u
                );
                if lbl != 0u {{
                    let pal = label_palette[lbl];
                    if pal.a > 0.0 {{
{shade}
                        hit_opaque = true;
{flag}
                        break;
                    }}
                }}
            }}
"#
    )
}

pub(crate) fn deferred_label_shade_wgsl() -> String {
    let shade = label_surface_shade_wgsl("hit_t", "hit_lbl");
    format!(
        r#"
    if hit_is_label {{
        let pal = label_palette[hit_lbl];
{shade}
    }}
"#
    )
}

pub(crate) fn iso_surface_shade_wgsl(t_var: &str, prev_code_var: &str) -> String {
    format!(
        r#"
                        var t_lo = max(t_enter, {t_var} - dt);
                        var t_hi = {t_var};
                        for (var iter: u32 = 0u; iter < 4u; iter = iter + 1u) {{
                            let tm = 0.5 * (t_lo + t_hi);
                            let vm_res = sample_channel_at_rel(ro + rd * tm, ch.channel_index, ch.dir_slot, target_lod, level_count, page_mask, trilinear, max_val_inv);
                            if vm_res.y > 0.5 {{
                                let sm = iso_side(vm_res.x, ch);
                                if sm == 0 || ({prev_code_var} != 0u && prev_side * sm < 0) {{
                                    t_hi = tm;
                                }} else {{
                                    t_lo = tm;
                                }}
                            }} else {{
                                t_lo = tm;
                            }}
                        }}
                        let p_hit = ro + rd * t_hi;
                        var n = -rd;
                        if clipped_entry && ({t_var} - t_enter) <= dt * 1.05 {{
                            let cn = normalize(u.clip_plane_rel.xyz);
                            n = select(cn, -cn, dot(cn, -rd) < 0.0);
                        }} else {{
                            let h_step = vec3<f32>(0.5) / u.inv_level_spacing.xyz;
                            let vc_res = sample_channel_at_rel(p_hit, ch.channel_index, ch.dir_slot, target_lod, level_count, page_mask, trilinear, max_val_inv);
                            let vc = vc_res.x;
                            let gxp = sample_channel_at_rel(p_hit + vec3<f32>(h_step.x, 0.0, 0.0), ch.channel_index, ch.dir_slot, target_lod, level_count, page_mask, trilinear, max_val_inv);
                            let gxm = sample_channel_at_rel(p_hit - vec3<f32>(h_step.x, 0.0, 0.0), ch.channel_index, ch.dir_slot, target_lod, level_count, page_mask, trilinear, max_val_inv);
                            let gyp = sample_channel_at_rel(p_hit + vec3<f32>(0.0, h_step.y, 0.0), ch.channel_index, ch.dir_slot, target_lod, level_count, page_mask, trilinear, max_val_inv);
                            let gym = sample_channel_at_rel(p_hit - vec3<f32>(0.0, h_step.y, 0.0), ch.channel_index, ch.dir_slot, target_lod, level_count, page_mask, trilinear, max_val_inv);
                            let gzp = sample_channel_at_rel(p_hit + vec3<f32>(0.0, 0.0, h_step.z), ch.channel_index, ch.dir_slot, target_lod, level_count, page_mask, trilinear, max_val_inv);
                            let gzm = sample_channel_at_rel(p_hit - vec3<f32>(0.0, 0.0, h_step.z), ch.channel_index, ch.dir_slot, target_lod, level_count, page_mask, trilinear, max_val_inv);
                            let gx = select(vc, gxp.x, gxp.y > 0.5) - select(vc, gxm.x, gxm.y > 0.5);
                            let gy = select(vc, gyp.x, gyp.y > 0.5) - select(vc, gym.x, gym.y > 0.5);
                            let gz = select(vc, gzp.x, gzp.y > 0.5) - select(vc, gzm.x, gzm.y > 0.5);
                            let grad = vec3<f32>(gx, gy, gz) * u.inv_level_spacing.xyz;
                            let glen = length(grad);
                            if glen > 1e-6 {{
                                n = -grad / glen;
                                if dot(n, -rd) < 0.0 {{
                                    n = -n;
                                }}
                            }}
                        }}
                        let ldir = normalize(u.light_dir.xyz);
                        let diff = max(dot(n, ldir), 0.0);
                        let hv = ldir - rd;
                        let hv_len = length(hv);
                        let half_v = select(n, hv / max(hv_len, 1e-5), hv_len > 1e-5);
                        let spec = select(0.0, pow(max(dot(n, half_v), 0.0), 40.0), diff > 0.0 && hv_len > 1e-5);
                        var base_col = shade_channel(1.0, ch);
                        if label_u.params.x != 0u {{
                            var iso_lbl = sample_label_at_rel(p_hit, label_lod);
                            if iso_lbl == 0u {{
                                iso_lbl = sample_label_at_rel(p_hit + rd * (0.65 / vox_per_unit), label_lod);
                            }}
                            if iso_lbl != 0u {{
                                let pal = label_palette[iso_lbl];
                                if pal.a > 0.0 {{
                                    base_col = mix(base_col, pal.rgb, label_u.opacity.x);
                                }}
                            }}
                        }}
                        opaque_rgb = base_col * (u.light_params.x + u.light_params.y * diff) + vec3<f32>(u.light_params.z * spec);
"#
    )
}

pub(crate) fn ray_step_coords_wgsl() -> &'static str {
    r#"
        var sample_t = t;
        if jitter_mode == 2u {
            sample_t = t + (hash_jitter(pos_xy, step + 1u) - 0.5) * jitter_strength * dt;
        }
        sample_t = clamp(sample_t, t_enter, t_exit);
        let p_rel = ro + rd * sample_t;
        let v_rel = u.eye_level_voxel_frac.xyz + p_rel * u.inv_level_spacing.xyz;
        let vf = vec3<i32>(floor(v_rel));
        let vi = u.eye_level_voxel_int.xyz + vf;
"#
}

pub(crate) fn scalar_brick_lookup_wgsl(ch_var: &str) -> String {
    format!(
        r#"
                    var entry: PageTableEntry;
                    entry.flags = 0u;
                    var found_lod = target_lod;
                    if u.scalar_dir_dims.x != 0u {{
                        let de = lookup_scalar_direct(bx, by, bz, {ch_var}.dir_slot);
                        let dfl = de.flags_page_slot >> 30u;
                        if dfl != 0u {{
                            if dfl == 2u && (de.flags_page_slot & 1u) != 0u {{
                                entry.flags = 4u;
                                entry.page_slot = 0u;
                                entry.min_max = 0u;
                            }} else {{
                                entry.flags = dfl;
                                entry.page_slot = de.flags_page_slot & 0x3FFFFFFFu;
                                entry.min_max = de.min_max;
                            }}
                            found_lod = target_lod;
                        }}
                    }}
                    if entry.flags == 0u {{
                        for (var lod: u32 = target_lod; lod < level_count; lod = lod + 1u) {{
                            let r = u.level_rel_scale[lod].xyz;
                            let fvi = vu / r;
                            let e = lookup_page_table(fvi.x / 64u, fvi.y / 64u, fvi.z / 64u, {ch_var}.channel_index, lod, page_mask, page_max_probes);
                            if e.flags != 0u {{
                                entry = e;
                                found_lod = lod;
                                break;
                            }}
                        }}
                    }}
"#
    )
}

pub(crate) fn empty_brick_skip_wgsl() -> &'static str {
    r#"
            let frac = v_rel - vec3<f32>(vf);
            let local_v = vec3<f32>(
                f32(vu.x % 64u) + frac.x,
                f32(vu.y % 64u) + frac.y,
                f32(vu.z % 64u) + frac.z
            );

            if !brick_any_active {
                let step_x = select(1e30, select(-local_v.x, 64.0 - local_v.x, dir_vox.x > 0.0) / dir_vox.x, abs(dir_vox.x) > 1e-9);
                let step_y = select(1e30, select(-local_v.y, 64.0 - local_v.y, dir_vox.y > 0.0) / dir_vox.y, abs(dir_vox.y) > 1e-9);
                let step_z = select(1e30, select(-local_v.z, 64.0 - local_v.z, dir_vox.z > 0.0) / dir_vox.z, abs(dir_vox.z) > 1e-9);
                let skip_t = max(min(min(step_x, step_y), step_z) + 1e-4 * dt, dt);
                t = t + skip_t;
                if t > t_exit {
                    break;
                }
                continue;
            }
"#
}

pub(crate) fn sample_packed_brick_wgsl(sample_brk: &str, on_void_stmt: &str) -> String {
    format!(
        r#"
                var raw_norm = f32(packed & 0xFFFFu) * max_val_inv;
                if fl == 1u || fl == 3u {{
                    var sample_local_v = local_v;
                    let flod = (packed >> 26u) & 15u;
                    if flod != target_lod {{
                        let r = u.level_rel_scale[flod].xyz;
                        let fvi = vu / r;
                        let rem = vec3<f32>(vu % r);
                        let ffrac = (rem + frac) / vec3<f32>(r);
                        sample_local_v = vec3<f32>(
                            f32(fvi.x % 64u) + ffrac.x,
                            f32(fvi.y % 64u) + ffrac.y,
                            f32(fvi.z % 64u) + ffrac.z
                        );
                    }}
                    let page = (packed >> 23u) & 7u;
                    if fl == 3u {{
                        let mslot = packed & 0x007FFFFFu;
                        let mb = mask_base_for_slot(page, mslot, u.page_slots.xyz);
                        if mb != 0u {{
                            let mlv = vec3<u32>(clamp(vec3<i32>(floor(sample_local_v)), vec3<i32>(0), vec3<i32>(63)));
                            if !is_mask_valid(mb, mlv.x, mlv.y, mlv.z) {{
                                {on_void_stmt}
                                continue;
                            }}
                        }}
                    }}
                    {sample_brk}
                }}
"#
    )
}

pub(crate) fn one_ch_brick_entry_wgsl() -> String {
    let step_coords = ray_step_coords_wgsl();
    let lbl_lookup = label_brick_lookup_wgsl();
    format!(
        r#"
{step_coords}
        if vi.x < 0 || vi.y < 0 || vi.z < 0 ||
           u32(vi.x) >= u.level_dims.x || u32(vi.y) >= u.level_dims.y || u32(vi.z) >= u.level_dims.z {{
            t = t + dt;
            step = step + 1u;
            continue;
        }}

        let vu = vec3<u32>(vi);
        let bx = vu.x / 64u;
        let by = vu.y / 64u;
        let bz = vu.z / 64u;
        let frac = v_rel - vec3<f32>(vf);
        let local_v = vec3<f32>(
            f32(vu.x % 64u) + frac.x,
            f32(vu.y % 64u) + frac.y,
            f32(vu.z % 64u) + frac.z
        );

        let max_lx = f32(min(64u, u.level_dims.x - bx * 64u));
        let max_ly = f32(min(64u, u.level_dims.y - by * 64u));
        let max_lz = f32(min(64u, u.level_dims.z - bz * 64u));
        let ex_x = select(1e30, select(-local_v.x, max_lx - local_v.x, dir_vox.x > 0.0) / dir_vox.x, abs(dir_vox.x) > 1e-9);
        let ex_y = select(1e30, select(-local_v.y, max_ly - local_v.y, dir_vox.y > 0.0) / dir_vox.y, abs(dir_vox.y) > 1e-9);
        let ex_z = select(1e30, select(-local_v.z, max_lz - local_v.z, dir_vox.z > 0.0) / dir_vox.z, abs(dir_vox.z) > 1e-9);
        let brick_span_t = min(min(ex_x, ex_y), ex_z);

        var brick_any_active = false;
        var brick_has_label = false;
        var brick_lbl_page = 0u;
        var brick_lbl_slot = 0u;
{lbl_lookup}
"#
    )
}

pub(crate) fn one_ch_brick_steps_setup_wgsl() -> &'static str {
    r#"
        var n_steps = 1u;
        if jitter_mode != 2u && t >= t_enter {
            let safe_span = max(min(brick_span_t - 1e-4 * dt, t_exit - t), 0.0);
            n_steps = min(u32(floor(safe_span / dt)) + 1u, actual_steps - step);
        }

        var sv0 = local_v;
        var dsv = dv_step;
        if b_ch_active && !b_const && b_flod != target_lod {
            let r = u.level_rel_scale[b_flod].xyz;
            let rf = vec3<f32>(r);
            let fvi = vu / r;
            let rem = vec3<f32>(vu % r);
            let ffrac = (rem + frac) / rf;
            sv0 = vec3<f32>(
                f32(fvi.x % 64u) + ffrac.x,
                f32(fvi.y % 64u) + ffrac.y,
                f32(fvi.z % 64u) + ffrac.z
            );
            dsv = dv_step / rf;
        }
"#
}
