use crate::glass_detect::SampledSlice;

#[derive(Clone, Copy)]
enum QuantAxis {
    U,
    V,
}

#[derive(Clone, Copy)]
struct SliceFit {
    phi_deg: f64,
    score: f64,
}

fn max_gap(coords: &[u32]) -> u32 {
    coords
        .windows(2)
        .map(|w| w[1].saturating_sub(w[0]))
        .max()
        .unwrap_or(1)
        .max(1)
}

fn fold_axial_deg(deg: f64) -> f64 {
    let mut a = (deg + 90.0).rem_euclid(180.0) - 90.0;
    if a <= -90.0 {
        a += 180.0;
    }
    a
}

fn axial_dist_deg(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(180.0);
    d.min(180.0 - d)
}

fn axial_weighted_mean_deg(items: &[(f64, f64)]) -> f64 {
    let mut s = 0.0;
    let mut c = 0.0;
    for &(deg, w) in items {
        let r = (2.0 * deg).to_radians();
        s += w * r.sin();
        c += w * r.cos();
    }
    fold_axial_deg(0.5 * s.atan2(c).to_degrees())
}

fn collect_hist_peaks(e1: &[[f64; 2]], e2: &[[f64; 2]]) -> Vec<f64> {
    const KERNEL: [f64; 7] = [
        1.0 / 16.0,
        2.0 / 16.0,
        3.0 / 16.0,
        4.0 / 16.0,
        3.0 / 16.0,
        2.0 / 16.0,
        1.0 / 16.0,
    ];
    let mut hist = [0.0f64; 180];
    let mut total_oblique = 0.0f64;
    for curve in [e1, e2] {
        let len = curve.len();
        if len < 4 {
            continue;
        }
        let mut strides = [
            (len / 8).clamp(2, len - 1),
            (len / 4).clamp(2, len - 1),
            (len / 2).clamp(2, len - 1),
        ];
        strides.sort_unstable();
        let mut unique_strides = Vec::with_capacity(3);
        for s in strides {
            if unique_strides.last().copied() != Some(s) {
                unique_strides.push(s);
            }
        }
        for s in unique_strides {
            for i in 0..(len - s) {
                let du = curve[i + s][0] - curve[i][0];
                let dv = curve[i + s][1] - curve[i][1];
                let chord_len = du.hypot(dv);
                if chord_len <= 1e-12 {
                    continue;
                }
                let phi_deg = fold_axial_deg(dv.atan2(du).to_degrees());
                if phi_deg.abs() < 2.0 || phi_deg.abs() > 88.0 {
                    continue;
                }
                total_oblique += chord_len;
                let bin = ((phi_deg + 90.0).floor() as i32).rem_euclid(180);
                for (k_idx, &w) in KERNEL.iter().enumerate() {
                    let b = (bin + (k_idx as i32) - 3).rem_euclid(180) as usize;
                    hist[b] += chord_len * w;
                }
            }
        }
    }
    if total_oblique <= 1e-12 {
        return Vec::new();
    }
    let mut local_peaks: Vec<(usize, f64)> = Vec::new();
    for b in 0..180usize {
        let prev = hist[(b + 179) % 180];
        let next = hist[(b + 1) % 180];
        let cur = hist[b];
        if cur > 0.0 && cur >= prev && cur >= next {
            local_peaks.push((b, cur));
        }
    }
    local_peaks.sort_by(|a, b| b.1.total_cmp(&a.1));

    let mut chosen: Vec<f64> = Vec::new();
    for (bin, _) in local_peaks {
        let deg = (bin as f64 + 0.5) - 90.0;
        if chosen.iter().any(|&p| axial_dist_deg(p, deg) < 15.0) {
            continue;
        }
        let mut band_sum = 0.0;
        for off in -6..=6i32 {
            let idx = (bin as i32 + off).rem_euclid(180) as usize;
            band_sum += hist[idx];
        }
        if band_sum >= 0.15 * total_oblique {
            chosen.push(deg);
            if chosen.len() == 2 {
                break;
            }
        }
    }
    chosen
}

#[allow(clippy::too_many_arguments)]
fn extract_edge_inliers(
    pts: &[[f64; 2]],
    n: [f64; 2],
    t: [f64; 2],
    tol: f64,
    t_step: f64,
    q_tan: f64,
    q_step: f64,
    min_phys: f64,
) -> Vec<[f64; 2]> {
    if pts.len() < 6 {
        return Vec::new();
    }
    let mut ds: Vec<f64> = pts.iter().map(|p| p[0] * n[0] + p[1] * n[1]).collect();
    ds.sort_by(f64::total_cmp);
    let mut best_l = 0usize;
    let mut best_r = 0usize;
    let mut best_cnt = 0usize;
    let mut l = 0usize;
    for r in 0..ds.len() {
        while ds[r] - ds[l] > 2.0 * tol {
            l += 1;
        }
        let cnt = r - l + 1;
        if cnt > best_cnt {
            best_cnt = cnt;
            best_l = l;
            best_r = r;
        }
    }
    if best_cnt < 6 {
        return Vec::new();
    }
    let d_mode = ds[(best_l + best_r) / 2];

    let mut strip: Vec<([f64; 2], f64)> = pts
        .iter()
        .filter_map(|&p| {
            let d = p[0] * n[0] + p[1] * n[1];
            ((d - d_mode).abs() <= tol).then_some((p, p[0] * t[0] + p[1] * t[1]))
        })
        .collect();
    if strip.len() < 6 {
        return Vec::new();
    }
    strip.sort_by(|a, b| a.1.total_cmp(&b.1));

    let split_gap = 3.5 * t_step + 1.1 * q_tan;
    let mut best_run: &[([f64; 2], f64)] = &[];
    let mut best_span = -1.0f64;
    let mut run_start = 0usize;
    for i in 1..=strip.len() {
        let end_run = i == strip.len() || (strip[i].1 - strip[i - 1].1) > split_gap;
        if end_run {
            let run = &strip[run_start..i];
            if run.len() >= 6 {
                let span = run[run.len() - 1].1 - run[0].1;
                if span > best_span
                    || ((span - best_span).abs() <= 1e-12 && run.len() > best_run.len())
                {
                    best_span = span;
                    best_run = run;
                }
            }
            run_start = i;
        }
    }
    let min_edge_span = (4.0 * q_step).max(0.10 * min_phys);
    if best_run.len() < 6 || best_span < min_edge_span {
        return Vec::new();
    }
    best_run.iter().map(|&(p, _)| p).collect()
}

fn edge_scatter(pts: &[[f64; 2]]) -> (f64, f64, f64) {
    if pts.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let inv_n = 1.0 / (pts.len() as f64);
    let mut mu = 0.0;
    let mut mv = 0.0;
    for p in pts {
        mu += p[0];
        mv += p[1];
    }
    mu *= inv_n;
    mv *= inv_n;
    let mut suu = 0.0;
    let mut suv = 0.0;
    let mut svv = 0.0;
    for p in pts {
        let du = p[0] - mu;
        let dv = p[1] - mv;
        suu += du * du;
        suv += du * dv;
        svv += dv * dv;
    }
    (suu, suv, svv)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_curve_pair(
    e1: &[[f64; 2]],
    e2: &[[f64; 2]],
    q_axis: QuantAxis,
    du_step: f64,
    dv_step: f64,
    phys_u: f64,
    phys_v: f64,
) -> Option<SliceFit> {
    let peaks = collect_hist_peaks(e1, e2);
    if peaks.is_empty() {
        return None;
    }
    let q_step = match q_axis {
        QuantAxis::U => du_step,
        QuantAxis::V => dv_step,
    };
    let min_phys = phys_u.min(phys_v);
    let mut best: Option<SliceFit> = None;

    for peak_deg in peaks {
        let mut phi = peak_deg.to_radians();
        let mut i1: Vec<[f64; 2]> = Vec::new();
        let mut i2: Vec<[f64; 2]> = Vec::new();
        let mut ok = true;

        for iter in 0..2usize {
            let sin_p = phi.sin();
            let cos_p = phi.cos();
            let n = [-sin_p, cos_p];
            let t = [cos_p, sin_p];
            let (q_perp, q_tan, t_step) = match q_axis {
                QuantAxis::U => (
                    du_step * sin_p.abs(),
                    du_step * cos_p.abs(),
                    dv_step / sin_p.abs().max(1e-3),
                ),
                QuantAxis::V => (
                    dv_step * cos_p.abs(),
                    dv_step * sin_p.abs(),
                    du_step / cos_p.abs().max(1e-3),
                ),
            };
            let max_line_len = (phys_u / cos_p.abs().max(1e-6)).min(phys_v / sin_p.abs().max(1e-6));
            let tol = if iter == 0 {
                (2.0 * q_perp).max(0.75 * q_step).max(0.015 * max_line_len)
            } else {
                (1.5 * q_perp).max(0.75 * q_step)
            };
            i1 = extract_edge_inliers(e1, n, t, tol, t_step, q_tan, q_step, min_phys);
            i2 = extract_edge_inliers(e2, n, t, tol, t_step, q_tan, q_step, min_phys);
            if i1.is_empty() && i2.is_empty() {
                ok = false;
                break;
            }
            let (a_uu, a_uv, a_vv) = edge_scatter(&i1);
            let (b_uu, b_uv, b_vv) = edge_scatter(&i2);
            let s_uu = a_uu + b_uu;
            let s_uv = a_uv + b_uv;
            let s_vv = a_vv + b_vv;
            if (s_uu - s_vv).hypot(2.0 * s_uv) <= 1e-12 {
                ok = false;
                break;
            }
            phi = 0.5 * (2.0 * s_uv).atan2(s_uu - s_vv);
        }
        if !ok {
            continue;
        }

        let phi_deg = fold_axial_deg(phi.to_degrees());
        if phi_deg.abs() < 2.0 || phi_deg.abs() > 88.0 {
            continue;
        }
        let sin_p = phi.sin();
        let cos_p = phi.cos();
        let n = [-sin_p, cos_p];
        let t = [cos_p, sin_p];
        let q_perp = match q_axis {
            QuantAxis::U => du_step * sin_p.abs(),
            QuantAxis::V => dv_step * cos_p.abs(),
        };
        let max_line_len = (phys_u / cos_p.abs().max(1e-6)).min(phys_v / sin_p.abs().max(1e-6));

        let mut spans = [0.0f64; 2];
        let mut sq_err_sum = 0.0f64;
        let mut total_pts = 0usize;
        let mut curved = false;

        for (idx, edge) in [&i1, &i2].into_iter().enumerate() {
            if edge.is_empty() {
                continue;
            }
            let mut td: Vec<(f64, f64)> = edge
                .iter()
                .map(|p| (p[0] * t[0] + p[1] * t[1], p[0] * n[0] + p[1] * n[1]))
                .collect();
            td.sort_by(|a, b| a.0.total_cmp(&b.0));
            let span = td[td.len() - 1].0 - td[0].0;
            spans[idx] = span;

            let mean_d = td.iter().map(|&(_, d)| d).sum::<f64>() / (td.len() as f64);
            for &(_, d) in &td {
                let dd = d - mean_d;
                sq_err_sum += dd * dd;
            }
            total_pts += td.len();

            let k = td.len() / 3;
            let d_left = td[..k].iter().map(|&(_, d)| d).sum::<f64>() / (k as f64);
            let mid_len = td.len() - 2 * k;
            let d_mid = td[k..td.len() - k].iter().map(|&(_, d)| d).sum::<f64>() / (mid_len as f64);
            let d_right = td[td.len() - k..].iter().map(|&(_, d)| d).sum::<f64>() / (k as f64);
            let sagitta = (d_mid - 0.5 * (d_left + d_right)).abs();
            if sagitta > (0.60 * q_perp).max(0.30 * q_step)
                || sagitta > (0.015 * span).max(0.40 * q_perp)
            {
                curved = true;
                break;
            }
        }
        if curved || total_pts == 0 {
            continue;
        }
        let max_edge_span = spans[0].max(spans[1]);
        if max_edge_span < 0.20 * max_line_len {
            continue;
        }
        let rms = (sq_err_sum / (total_pts as f64)).sqrt();
        if rms > (1.5 * q_perp).max(0.75 * q_step)
            || rms > (0.025 * max_edge_span).max(0.45 * q_perp)
        {
            continue;
        }
        let both_bonus = if !i1.is_empty() && !i2.is_empty() {
            1.1
        } else {
            1.0
        };
        let score = (spans[0] + spans[1]) * both_bonus;
        let cand = SliceFit { phi_deg, score };
        if best.is_none_or(|b| cand.score > b.score) {
            best = Some(cand);
        }
    }
    best
}

fn fit_slice_oblique_angle(slice: &SampledSlice) -> Option<SliceFit> {
    let nu = slice.u_vox.len();
    let nv = slice.v_vox.len();
    if nu < 8 || nv < 8 {
        return None;
    }
    let valid = slice.valid_mask();
    let du_step = slice.su * f64::from(max_gap(&slice.u_vox));
    let dv_step = slice.sv * f64::from(max_gap(&slice.v_vox));
    let phys_u = f64::from(slice.dim_u) * slice.su;
    let phys_v = f64::from(slice.dim_v) * slice.sv;

    let mut u_lo = Vec::with_capacity(nv);
    let mut u_hi = Vec::with_capacity(nv);
    for vi in 0..nv {
        let row = &valid[vi * nu..(vi + 1) * nu];
        let Some(first) = row.iter().position(|&v| v) else {
            continue;
        };
        let last = row.iter().rposition(|&v| v).unwrap_or(first);
        let v_pos = (f64::from(slice.v_vox[vi]) + 0.5) * slice.sv;
        if first > 0 && slice.u_vox[first] > 0 {
            let u_pos = 0.5
                * ((f64::from(slice.u_vox[first - 1]) + 1.0) + f64::from(slice.u_vox[first]))
                * slice.su;
            u_lo.push([u_pos, v_pos]);
        }
        if last + 1 < nu && slice.u_vox[last] + 1 < slice.dim_u {
            let u_pos = 0.5
                * ((f64::from(slice.u_vox[last]) + 1.0) + f64::from(slice.u_vox[last + 1]))
                * slice.su;
            u_hi.push([u_pos, v_pos]);
        }
    }

    let mut v_lo = Vec::with_capacity(nu);
    let mut v_hi = Vec::with_capacity(nu);
    for ui in 0..nu {
        let mut first = None;
        let mut last = 0usize;
        for vi in 0..nv {
            if valid[vi * nu + ui] {
                if first.is_none() {
                    first = Some(vi);
                }
                last = vi;
            }
        }
        let Some(first) = first else {
            continue;
        };
        let u_pos = (f64::from(slice.u_vox[ui]) + 0.5) * slice.su;
        if first > 0 && slice.v_vox[first] > 0 {
            let v_pos = 0.5
                * ((f64::from(slice.v_vox[first - 1]) + 1.0) + f64::from(slice.v_vox[first]))
                * slice.sv;
            v_lo.push([u_pos, v_pos]);
        }
        if last + 1 < nv && slice.v_vox[last] + 1 < slice.dim_v {
            let v_pos = 0.5
                * ((f64::from(slice.v_vox[last]) + 1.0) + f64::from(slice.v_vox[last + 1]))
                * slice.sv;
            v_hi.push([u_pos, v_pos]);
        }
    }

    let fit_u = evaluate_curve_pair(&u_lo, &u_hi, QuantAxis::U, du_step, dv_step, phys_u, phys_v);
    let fit_v = evaluate_curve_pair(&v_lo, &v_hi, QuantAxis::V, du_step, dv_step, phys_u, phys_v);
    match (fit_u, fit_v) {
        (Some(a), Some(b)) => Some(if a.score >= b.score { a } else { b }),
        (a, b) => a.or(b),
    }
}

pub(crate) fn aggregate_plane_slices(slices: &[SampledSlice]) -> Option<(f64, f64)> {
    if slices.is_empty() {
        return None;
    }
    let fits: Vec<SliceFit> = slices.iter().filter_map(fit_slice_oblique_angle).collect();
    let min_cluster = if slices.len() >= 2 { 2usize } else { 1usize };
    if fits.len() < min_cluster {
        return None;
    }

    let mut best_cluster: Vec<SliceFit> = Vec::new();
    let mut best_mean_score = -1.0f64;
    for anchor in &fits {
        let members: Vec<SliceFit> = fits
            .iter()
            .copied()
            .filter(|f| axial_dist_deg(f.phi_deg, anchor.phi_deg) <= 2.0)
            .collect();
        if members.len() < min_cluster {
            continue;
        }
        let mean_score = members.iter().map(|f| f.score).sum::<f64>() / (members.len() as f64);
        if members.len() > best_cluster.len()
            || (members.len() == best_cluster.len() && mean_score > best_mean_score)
        {
            best_mean_score = mean_score;
            best_cluster = members;
        }
    }
    if best_cluster.len() < min_cluster {
        return None;
    }
    let weighted: Vec<(f64, f64)> = best_cluster.iter().map(|f| (f.phi_deg, f.score)).collect();
    let mean_deg = axial_weighted_mean_deg(&weighted);
    if mean_deg.abs() < 2.0 || mean_deg.abs() > 88.0 {
        return None;
    }
    Some((mean_deg, best_mean_score))
}
