use crate::camera::{CameraView, SlicePlane};
use crate::params::{
    ChannelAppearance, ClipBounds, Filtering, MAX_VOLUME_CHANNELS, PickResult, RenderMode,
    finite_or,
};
use crate::picking::map_intensity_cpu;
use crate::uniforms::MAX_LOD_LEVELS;
use glam::DVec3;
use m4d_format::{Manifest, dataset_physical_extent, physical_to_voxel};

pub struct VolumePickQuery<'a> {
    pub view: &'a CameraView,
    pub pixel: [f64; 2],
    pub timepoint: u32,
    pub lod: u32,
    pub filtering: Filtering,
    pub clip: &'a ClipBounds,
    pub clip_plane: Option<[f64; 4]>,
    pub appearances: &'a [ChannelAppearance],
    pub pick_labels: bool,
    pub section_planes: &'a [SlicePlane],
}

struct LevelSampler<'a, F> {
    level_spacing: DVec3,
    dims: [u32; 3],
    timepoint: u32,
    lod: u32,
    filtering: Filtering,
    sample_level_voxel: &'a mut F,
}

impl<F: FnMut(u32, u32, u32, [u32; 3]) -> Option<f32>> LevelSampler<'_, F> {
    fn sample_trilinear(&mut self, world: DVec3, c: u32) -> Option<f32> {
        let vx = world.x / self.level_spacing.x - 0.5;
        let vy = world.y / self.level_spacing.y - 0.5;
        let vz = world.z / self.level_spacing.z - 0.5;
        let max_x = self.dims[0].saturating_sub(1) as i64;
        let max_y = self.dims[1].saturating_sub(1) as i64;
        let max_z = self.dims[2].saturating_sub(1) as i64;
        let x0f = vx.floor();
        let y0f = vy.floor();
        let z0f = vz.floor();
        let fx = (vx - x0f) as f32;
        let fy = (vy - y0f) as f32;
        let fz = (vz - z0f) as f32;
        let x0 = (x0f as i64).clamp(0, max_x) as u32;
        let y0 = (y0f as i64).clamp(0, max_y) as u32;
        let z0 = (z0f as i64).clamp(0, max_z) as u32;
        let x1 = ((x0f as i64) + 1).clamp(0, max_x) as u32;
        let y1 = ((y0f as i64) + 1).clamp(0, max_y) as u32;
        let z1 = ((z0f as i64) + 1).clamp(0, max_z) as u32;

        let t = self.timepoint;
        let l = self.lod;
        let c000 = (self.sample_level_voxel)(t, c, l, [x0, y0, z0])?;
        let c100 = (self.sample_level_voxel)(t, c, l, [x1, y0, z0])?;
        let c010 = (self.sample_level_voxel)(t, c, l, [x0, y1, z0])?;
        let c110 = (self.sample_level_voxel)(t, c, l, [x1, y1, z0])?;
        let c001 = (self.sample_level_voxel)(t, c, l, [x0, y0, z1])?;
        let c101 = (self.sample_level_voxel)(t, c, l, [x1, y0, z1])?;
        let c011 = (self.sample_level_voxel)(t, c, l, [x0, y1, z1])?;
        let c111 = (self.sample_level_voxel)(t, c, l, [x1, y1, z1])?;

        let c00 = c000 + (c100 - c000) * fx;
        let c10 = c010 + (c110 - c010) * fx;
        let c01 = c001 + (c101 - c001) * fx;
        let c11 = c011 + (c111 - c011) * fx;
        let c0 = c00 + (c10 - c00) * fy;
        let c1 = c01 + (c11 - c01) * fy;
        Some(c0 + (c1 - c0) * fz)
    }

    fn sample_iso(&mut self, world: DVec3, c: u32) -> Option<f32> {
        if self.filtering == Filtering::Trilinear
            && let Some(v) = self.sample_trilinear(world, c)
        {
            return Some(v);
        }
        let lxyz = world_to_level_xyz(world, self.level_spacing, self.dims)?;
        (self.sample_level_voxel)(self.timepoint, c, self.lod, lxyz)
    }

    fn sample_all_channels(
        &mut self,
        lxyz: [u32; 3],
        appearances: &[ChannelAppearance],
    ) -> Vec<f32> {
        let mut vals = vec![f32::NAN; appearances.len()];
        for (c, app) in appearances.iter().enumerate() {
            if !app.visible {
                continue;
            }
            if let Some(raw) = (self.sample_level_voxel)(self.timepoint, c as u32, self.lod, lxyz) {
                vals[c] = raw;
            }
        }
        vals
    }
}

pub fn pick_volume_ray_cached(
    manifest: &Manifest,
    query: &VolumePickQuery<'_>,
    mut sample_level_voxel: impl FnMut(u32, u32, u32, [u32; 3]) -> Option<f32>,
    mut sample_label_full: impl FnMut([u32; 3]) -> u16,
) -> PickResult {
    if manifest.levels.is_empty() {
        return PickResult::default();
    }
    let level_idx =
        (query.lod as usize).min(manifest.levels.len().min(MAX_LOD_LEVELS).saturating_sub(1));
    let level = &manifest.levels[level_idx];
    let extent = dataset_physical_extent(manifest);
    let clip = query.clip.clamped();
    let bmin = DVec3::new(
        extent.x * clip.min_norm[0],
        extent.y * clip.min_norm[1],
        extent.z * clip.min_norm[2],
    );
    let bmax = DVec3::new(
        extent.x * clip.max_norm[0],
        extent.y * clip.max_norm[1],
        extent.z * clip.max_norm[2],
    );

    let (ro_rel, rd_f32) = query
        .view
        .pixel_ray_camera_relative(query.pixel[0], query.pixel[1]);
    let ro = query.view.eye_world + ro_rel.as_dvec3();
    let rd = rd_f32.as_dvec3().normalize();
    let (aabb_enter, aabb_exit) = intersect_aabb_f64(ro, rd, bmin, bmax);
    if aabb_exit < aabb_enter {
        return PickResult::default();
    }

    let mut section_hit_t: Option<f64> = None;
    for sp in query.section_planes {
        let n = sp.normal();
        let denom = rd.dot(n);
        if denom.abs() < 1e-9 {
            continue;
        }
        let t_p = (sp.origin_world - ro).dot(n) / denom;
        if t_p < 0.0 {
            continue;
        }
        let p = ro + rd * t_p;
        if p.x < bmin.x - 1e-6
            || p.y < bmin.y - 1e-6
            || p.z < bmin.z - 1e-6
            || p.x > bmax.x + 1e-6
            || p.y > bmax.y + 1e-6
            || p.z > bmax.z + 1e-6
        {
            continue;
        }
        let rel = p - sp.origin_world;
        if rel.dot(sp.u_axis).abs() <= sp.half_extent_uv[0]
            && rel.dot(sp.v_axis).abs() <= sp.half_extent_uv[1]
            && section_hit_t.is_none_or(|best| t_p < best)
        {
            section_hit_t = Some(t_p);
        }
    }

    let (mut t_enter, mut t_exit) = (aabb_enter, aabb_exit);
    let mut clipped_entry_normal: Option<DVec3> = None;
    if let Some(cp) = query.clip_plane {
        let pn = DVec3::new(cp[0], cp[1], cp[2]);
        let plen = pn.length();
        if pn.is_finite() && cp[3].is_finite() && plen > 1e-9 {
            let nn = pn / plen;
            let pd = cp[3] / plen;
            let s0 = nn.dot(ro) + pd;
            let denom = nn.dot(rd);
            if denom.abs() < 1e-9 {
                if s0 < 0.0 {
                    t_exit = t_enter - 1.0;
                }
            } else {
                let t_plane = -s0 / denom;
                if denom > 0.0 {
                    if t_plane > t_enter {
                        t_enter = t_plane;
                        let face_n = if nn.dot(-rd) < 0.0 { -nn } else { nn };
                        clipped_entry_normal = Some(face_n);
                    }
                } else {
                    t_exit = t_exit.min(t_plane);
                }
            }
        }
    }

    let ls = manifest.level_spacing_micrometers(level_idx);
    let level_spacing = DVec3::new(ls[0], ls[1], ls[2]);
    let mut sampler = LevelSampler {
        level_spacing,
        dims: level.dimensions_xyz,
        timepoint: query.timepoint,
        lod: level_idx as u32,
        filtering: query.filtering,
        sample_level_voxel: &mut sample_level_voxel,
    };

    let make_section_pick = |sampler: &mut LevelSampler<'_, _>, t_p: f64| {
        let p = ro + rd * t_p;
        let sample_xyz = world_to_level_xyz(p, level_spacing, level.dimensions_xyz).or_else(|| {
            if level.dimensions_xyz.contains(&0) {
                return None;
            }
            Some([
                ((p.x / level_spacing.x).floor() as i64)
                    .clamp(0, i64::from(level.dimensions_xyz[0] - 1)) as u32,
                ((p.y / level_spacing.y).floor() as i64)
                    .clamp(0, i64::from(level.dimensions_xyz[1] - 1)) as u32,
                ((p.z / level_spacing.z).floor() as i64)
                    .clamp(0, i64::from(level.dimensions_xyz[2] - 1)) as u32,
            ])
        });
        let channel_values = if let Some(lxyz) = sample_xyz {
            sampler.sample_all_channels(lxyz, query.appearances)
        } else {
            Vec::new()
        };
        PickResult {
            hit: true,
            world_pos: p,
            voxel_pos: physical_to_voxel(manifest, p),
            winning_channel: 0,
            raw_value: 0.0,
            surface_normal: None,
            channel_values,
        }
    };

    if let Some(t_p) = section_hit_t {
        if t_p <= t_enter {
            return make_section_pick(&mut sampler, t_p);
        }
        if t_p < t_exit {
            t_exit = t_p;
        }
    }
    if t_exit <= t_enter {
        if let Some(t_p) = section_hit_t {
            return make_section_pick(&mut sampler, t_p);
        }
        return PickResult::default();
    }

    let dir_vox = DVec3::new(
        rd.x / level_spacing.x,
        rd.y / level_spacing.y,
        rd.z / level_spacing.z,
    );
    let vox_per_unit = dir_vox.length().max(1e-6);
    let active_apps: Vec<(usize, &ChannelAppearance)> = query
        .appearances
        .iter()
        .enumerate()
        .filter(|(_, a)| a.visible)
        .take(MAX_VOLUME_CHANNELS)
        .collect();
    let any_iso = active_apps.iter().any(|(_, a)| a.mode == RenderMode::Iso);
    let (step_vox, max_steps) = if any_iso {
        (0.5, 4096usize)
    } else {
        (1.0, 2048usize)
    };
    let step_dist = (step_vox / vox_per_unit).max((t_exit - t_enter) / max_steps as f64);
    let steps = (((t_exit - t_enter) / step_dist).ceil() as usize).clamp(1, max_steps);
    let dt = (t_exit - t_enter) / steps as f64;
    let ch_len = active_apps.len();

    let max_value = f32::from(manifest.intensity_type.max_value());
    let mut prev_iso_side = vec![0i32; ch_len];
    let mut prev_iso_valid = vec![false; ch_len];
    let mut best_mip_score = vec![0.0f32; ch_len];
    let mut best_mip_raw = vec![0.0f32; ch_len];
    let mut best_mip_hit: Vec<Option<(DVec3, DVec3, f32)>> = vec![None; ch_len];

    let mut dvr_trans = 1.0f32;
    let mut best_dvr_weight = 0.0f32;
    let mut best_dvr: Option<PickResult> = None;

    for s in 0..steps {
        let t = t_enter + (s as f64 + 0.5) * dt;
        let world = ro + rd * t;
        let full_v = physical_to_voxel(manifest, world);
        if query.pick_labels
            && let Some(mut hit) = sampler.check_label_hit(
                manifest,
                world,
                full_v,
                rd,
                query.appearances,
                &mut sample_label_full,
            )
        {
            if let Some(cn) = clipped_entry_normal
                && (t - t_enter) <= dt * 1.05
            {
                hit.surface_normal = Some(cn);
            }
            return hit;
        }

        let Some(lxyz) = world_to_level_xyz(world, level_spacing, level.dimensions_xyz) else {
            continue;
        };

        let mut step_dvr_sigma = 0.0f32;
        let mut step_dvr_best_ch = 0u32;
        let mut step_dvr_best_raw = 0.0f32;
        let mut step_dvr_best_contrib = 0.0f32;

        for (slot, &(orig_ch, app)) in active_apps.iter().enumerate() {
            let ch_u32 = orig_ch as u32;
            if app.mode == RenderMode::Iso {
                let Some(raw) = sampler.sample_iso(world, ch_u32) else {
                    prev_iso_valid[slot] = false;
                    continue;
                };
                if !raw.is_finite() {
                    prev_iso_valid[slot] = false;
                    continue;
                }
                let side = iso_side_cpu(raw, app);
                let crossed = side == 0 || (prev_iso_valid[slot] && prev_iso_side[slot] * side < 0);
                if crossed {
                    let mut hit = sampler.refine_iso_hit(
                        manifest,
                        (ro, rd),
                        (t_enter, t, dt),
                        (ch_u32, raw, prev_iso_valid[slot], prev_iso_side[slot], lxyz),
                        app,
                        query.appearances,
                    );
                    if let Some(cn) = clipped_entry_normal
                        && (t - t_enter) <= dt * 1.05
                    {
                        hit.surface_normal = Some(cn);
                    }
                    return hit;
                }
                prev_iso_side[slot] = side;
                prev_iso_valid[slot] = true;
                continue;
            }
            let Some(raw) =
                (sampler.sample_level_voxel)(sampler.timepoint, ch_u32, sampler.lod, lxyz)
            else {
                continue;
            };
            let opacity = finite_or(app.opacity, 0.0).clamp(0.0, 1.0);
            if app.mode == RenderMode::Dvr {
                let mapped = map_intensity_cpu(raw, app, max_value);
                let density = finite_or(app.dvr_density, 0.0).max(0.0);
                if mapped > 0.0 && dvr_trans > 0.005 {
                    let sigma = mapped * density * opacity;
                    step_dvr_sigma += sigma;
                    if sigma > step_dvr_best_contrib {
                        step_dvr_best_contrib = sigma;
                        step_dvr_best_ch = ch_u32;
                        step_dvr_best_raw = raw;
                    }
                }
            } else {
                let mapped = map_intensity_cpu(raw, app, max_value);
                if mapped > 1e-3 {
                    let color_w = (finite_or(app.color[0], 0.0).clamp(0.0, 1.0)
                        + finite_or(app.color[1], 0.0).clamp(0.0, 1.0)
                        + finite_or(app.color[2], 0.0).clamp(0.0, 1.0))
                    .max(0.1);
                    let score = mapped * opacity * color_w;
                    let better_raw = if app.invert {
                        raw < best_mip_raw[slot]
                    } else {
                        raw > best_mip_raw[slot]
                    };
                    if best_mip_hit[slot].is_none()
                        || score > best_mip_score[slot] + 1e-6
                        || ((score - best_mip_score[slot]).abs() <= 1e-6 && better_raw)
                    {
                        best_mip_score[slot] = score;
                        best_mip_raw[slot] = raw;
                        best_mip_hit[slot] = Some((world, full_v, raw));
                    }
                }
            }
        }

        if step_dvr_sigma > 0.0 {
            let alpha = 1.0 - (-step_dvr_sigma * (dt * vox_per_unit) as f32).exp();
            let weight = dvr_trans * alpha;
            if weight > best_dvr_weight {
                best_dvr_weight = weight;
                best_dvr = Some(PickResult {
                    hit: true,
                    world_pos: world,
                    voxel_pos: full_v,
                    winning_channel: step_dvr_best_ch,
                    raw_value: step_dvr_best_raw,
                    surface_normal: None,
                    channel_values: Vec::new(),
                });
            }
            dvr_trans *= 1.0 - alpha;
        }
    }

    let mut best = PickResult::default();
    let mut win_mip_score = 0.0f32;
    for (slot, hit) in best_mip_hit.iter().enumerate() {
        if let Some((w, v, raw)) = *hit
            && best_mip_score[slot] > win_mip_score
        {
            win_mip_score = best_mip_score[slot];
            best = PickResult {
                hit: true,
                world_pos: w,
                voxel_pos: v,
                winning_channel: active_apps[slot].0 as u32,
                raw_value: raw,
                surface_normal: None,
                channel_values: Vec::new(),
            };
        }
    }
    if let Some(dvr_pick) = best_dvr
        && (!best.hit || best_dvr_weight > win_mip_score * 0.25)
    {
        best = dvr_pick;
    }

    if !best.hit
        && let Some(t_p) = section_hit_t
    {
        return make_section_pick(&mut sampler, t_p);
    }

    if best.hit
        && let Some(lxyz) = world_to_level_xyz(best.world_pos, level_spacing, level.dimensions_xyz)
    {
        best.channel_values = sampler.sample_all_channels(lxyz, query.appearances);
    }
    best
}

impl<F: FnMut(u32, u32, u32, [u32; 3]) -> Option<f32>> LevelSampler<'_, F> {
    fn check_label_hit(
        &mut self,
        manifest: &Manifest,
        world: DVec3,
        full_v: DVec3,
        rd: DVec3,
        appearances: &[ChannelAppearance],
        sample_label_full: &mut impl FnMut([u32; 3]) -> u16,
    ) -> Option<PickResult> {
        let dims_full = manifest.dimensions_xyz;
        let fvx = full_v.x.floor() as i64;
        let fvy = full_v.y.floor() as i64;
        let fvz = full_v.z.floor() as i64;
        if fvx < 0
            || fvy < 0
            || fvz < 0
            || fvx >= i64::from(dims_full[0])
            || fvy >= i64::from(dims_full[1])
            || fvz >= i64::from(dims_full[2])
        {
            return None;
        }
        let sx = fvx as u32;
        let sy = fvy as u32;
        let sz = fvz as u32;
        let lbl = sample_label_full([sx, sy, sz]);
        if lbl == 0 {
            return None;
        }
        let lxyz = world_to_level_xyz(world, self.level_spacing, self.dims).unwrap_or([0, 0, 0]);
        let vals = self.sample_all_channels(lxyz, appearances);
        let gx = f64::from(u8::from(
            sample_label_full([sx.saturating_sub(1), sy, sz]) == lbl,
        )) - f64::from(u8::from(
            sample_label_full([(sx + 1).min(dims_full[0] - 1), sy, sz]) == lbl,
        ));
        let gy = f64::from(u8::from(
            sample_label_full([sx, sy.saturating_sub(1), sz]) == lbl,
        )) - f64::from(u8::from(
            sample_label_full([sx, (sy + 1).min(dims_full[1] - 1), sz]) == lbl,
        ));
        let gz = f64::from(u8::from(
            sample_label_full([sx, sy, sz.saturating_sub(1)]) == lbl,
        )) - f64::from(u8::from(
            sample_label_full([sx, sy, (sz + 1).min(dims_full[2] - 1)]) == lbl,
        ));
        let sp = manifest.effective_spacing_micrometers();
        let grad = DVec3::new(gx / sp[0], gy / sp[1], gz / sp[2]);
        let mut n = -rd;
        if grad.length() > 1e-6 {
            n = grad.normalize();
            if n.dot(-rd) < 0.0 {
                n = -n;
            }
        }
        Some(PickResult {
            hit: true,
            world_pos: world,
            voxel_pos: full_v,
            winning_channel: 0,
            raw_value: 0.0,
            surface_normal: Some(n),
            channel_values: vals,
        })
    }

    fn refine_iso_hit(
        &mut self,
        manifest: &Manifest,
        ray: (DVec3, DVec3),
        t_range: (f64, f64, f64),
        hit_info: (u32, f32, bool, i32, [u32; 3]),
        app: &ChannelAppearance,
        appearances: &[ChannelAppearance],
    ) -> PickResult {
        let (ro, rd) = ray;
        let (t_enter, t, dt) = t_range;
        let (c, raw, prev_valid, prev_side, lxyz) = hit_info;
        let mut t_lo = (t - dt).max(t_enter);
        let mut t_hi = t;
        for _ in 0..5 {
            let tm = 0.5 * (t_lo + t_hi);
            let pm = ro + rd * tm;
            if let Some(vm) = self.sample_iso(pm, c) {
                let sm = iso_side_cpu(vm, app);
                if sm == 0 || (prev_valid && prev_side * sm < 0) {
                    t_hi = tm;
                } else {
                    t_lo = tm;
                }
            } else {
                t_lo = tm;
            }
        }
        let p_hit = ro + rd * t_hi;
        let v_hit = physical_to_voxel(manifest, p_hit);
        let hxyz = world_to_level_xyz(p_hit, self.level_spacing, self.dims).unwrap_or(lxyz);
        let h = self.level_spacing * 0.5;
        let gx = self
            .sample_iso(p_hit + DVec3::new(h.x, 0.0, 0.0), c)
            .unwrap_or(raw)
            - self
                .sample_iso(p_hit - DVec3::new(h.x, 0.0, 0.0), c)
                .unwrap_or(raw);
        let gy = self
            .sample_iso(p_hit + DVec3::new(0.0, h.y, 0.0), c)
            .unwrap_or(raw)
            - self
                .sample_iso(p_hit - DVec3::new(0.0, h.y, 0.0), c)
                .unwrap_or(raw);
        let gz = self
            .sample_iso(p_hit + DVec3::new(0.0, 0.0, h.z), c)
            .unwrap_or(raw)
            - self
                .sample_iso(p_hit - DVec3::new(0.0, 0.0, h.z), c)
                .unwrap_or(raw);
        let grad = DVec3::new(
            f64::from(gx) / self.level_spacing.x,
            f64::from(gy) / self.level_spacing.y,
            f64::from(gz) / self.level_spacing.z,
        );
        let mut n = -rd;
        if grad.length() > 1e-6 {
            n = -grad.normalize();
            if n.dot(-rd) < 0.0 {
                n = -n;
            }
        }
        let vals = self.sample_all_channels(hxyz, appearances);
        PickResult {
            hit: true,
            world_pos: p_hit,
            voxel_pos: v_hit,
            winning_channel: c,
            raw_value: raw,
            surface_normal: Some(n),
            channel_values: vals,
        }
    }
}

fn iso_side_cpu(raw: f32, app: &ChannelAppearance) -> i32 {
    let lo = finite_or(app.iso_low, 0.0);
    let hi = finite_or(app.iso_high, lo).max(lo);
    if raw < lo {
        -1
    } else if raw > hi {
        1
    } else {
        0
    }
}

fn world_to_level_xyz(world: DVec3, level_spacing: DVec3, dims: [u32; 3]) -> Option<[u32; 3]> {
    let vx = (world.x / level_spacing.x).floor() as i64;
    let vy = (world.y / level_spacing.y).floor() as i64;
    let vz = (world.z / level_spacing.z).floor() as i64;
    if vx < 0
        || vy < 0
        || vz < 0
        || vx >= i64::from(dims[0])
        || vy >= i64::from(dims[1])
        || vz >= i64::from(dims[2])
    {
        None
    } else {
        Some([vx as u32, vy as u32, vz as u32])
    }
}

fn intersect_aabb_f64(ro: DVec3, rd: DVec3, bmin: DVec3, bmax: DVec3) -> (f64, f64) {
    let inv = DVec3::new(
        if rd.x.abs() < 1e-12 { 1e30 } else { 1.0 / rd.x },
        if rd.y.abs() < 1e-12 { 1e30 } else { 1.0 / rd.y },
        if rd.z.abs() < 1e-12 { 1e30 } else { 1.0 / rd.z },
    );
    let t0 = (bmin - ro) * inv;
    let t1 = (bmax - ro) * inv;
    let tmin = t0.min(t1);
    let tmax = t0.max(t1);
    (
        tmin.x.max(tmin.y).max(tmin.z).max(0.0),
        tmax.x.min(tmax.y).min(tmax.z),
    )
}
