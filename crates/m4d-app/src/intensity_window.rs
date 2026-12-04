use m4d_format::ChannelInfo;

pub fn is_integer_source(ch: &ChannelInfo) -> bool {
    ch.source_type != "f32" && ch.source_type != "f64"
}

pub fn observed_source_range(ch: &ChannelInfo, hist: &[u64]) -> [f64; 2] {
    let [a, b] = ch.valid_observed_range;
    if a.is_finite() && b.is_finite() && b > a {
        return [a, b];
    }
    if let (Some(first), Some(last)) = (
        hist.iter().position(|&c| c > 0),
        hist.iter().rposition(|&c| c > 0),
    ) && last > first
    {
        return [
            ch.package_to_source(first as f64),
            ch.package_to_source(last as f64),
        ];
    }
    let [s0, s1] = ch.source_range;
    if s0.is_finite() && s1.is_finite() && s1 > s0 {
        [s0, s1]
    } else {
        [
            f64::from(ch.package_range[0]),
            f64::from(ch.package_range[1]).max(1.0),
        ]
    }
}

pub fn observed_package_range(ch: &ChannelInfo, hist: &[u64]) -> [f64; 2] {
    let [sa, sb] = observed_source_range(ch, hist);
    let pa = ch.source_to_package(sa);
    let pb = ch.source_to_package(sb);
    if pb > pa {
        [pa, pb]
    } else {
        [
            f64::from(ch.package_range[0]),
            f64::from(ch.package_range[1]).max(1.0),
        ]
    }
}

pub fn format_source_value(ch: &ChannelInfo, val: f64) -> String {
    if !val.is_finite() {
        return "--".to_string();
    }
    if is_integer_source(ch) {
        format!("{:.0}", val.round())
    } else {
        let span = (ch.source_range[1] - ch.source_range[0]).abs();
        if span >= 100.0 {
            format!("{val:.1}")
        } else if span >= 1.0 {
            format!("{val:.2}")
        } else {
            format!("{val:.4}")
        }
    }
}

pub fn min_source_width(ch: &ChannelInfo) -> f64 {
    let p_span = f64::from(ch.package_range[1].saturating_sub(ch.package_range[0])).max(1.0);
    let step = ((ch.source_range[1] - ch.source_range[0]).abs() / p_span).max(1e-6);
    if is_integer_source(ch) {
        step.max(1.0)
    } else {
        step
    }
}

pub struct BrightnessContrast {
    pub brightness_pct: f64,
    pub contrast: f64,
    pub max_contrast: f64,
}

pub fn compute_brightness_contrast(
    ch: &ChannelInfo,
    hist: &[u64],
    win_low_pkg: f32,
    win_high_pkg: f32,
    inverted: bool,
) -> BrightnessContrast {
    let [a, b] = observed_source_range(ch, hist);
    let domain = (b - a).max(1e-9);
    let low = ch.package_to_source(f64::from(win_low_pkg));
    let high = ch.package_to_source(f64::from(win_high_pkg));
    let width = (high - low).max(min_source_width(ch));
    let offset = ((a + b) - (low + high)) * 0.5;
    let sign = if inverted { -100.0 } else { 100.0 };
    let brightness_pct = (offset / domain) * sign;
    let contrast = (domain / width).max(0.01);
    let max_contrast = (domain / min_source_width(ch)).clamp(2.0, 200.0);
    BrightnessContrast {
        brightness_pct,
        contrast,
        max_contrast,
    }
}

pub fn window_from_brightness(
    ch: &ChannelInfo,
    hist: &[u64],
    win_low_pkg: f32,
    win_high_pkg: f32,
    inverted: bool,
    new_brightness_pct: f64,
) -> [f32; 2] {
    let [a, b] = observed_source_range(ch, hist);
    let domain = (b - a).max(1e-9);
    let low = ch.package_to_source(f64::from(win_low_pkg));
    let high = ch.package_to_source(f64::from(win_high_pkg));
    let width = (high - low).max(min_source_width(ch));
    let sign = if inverted { -100.0 } else { 100.0 };
    let center = (a + b) * 0.5 - domain * (new_brightness_pct / sign);
    let new_lo = center - width * 0.5;
    let new_hi = center + width * 0.5;
    source_window_to_pkg(ch, new_lo, new_hi)
}

pub fn window_from_contrast(
    ch: &ChannelInfo,
    hist: &[u64],
    win_low_pkg: f32,
    win_high_pkg: f32,
    new_contrast: f64,
) -> [f32; 2] {
    let [a, b] = observed_source_range(ch, hist);
    let domain = (b - a).max(1e-9);
    let low = ch.package_to_source(f64::from(win_low_pkg));
    let high = ch.package_to_source(f64::from(win_high_pkg));
    let center = (low + high) * 0.5;
    let min_w = min_source_width(ch);
    let width = (domain / new_contrast.max(0.05)).max(min_w);
    source_window_to_pkg(ch, center - width * 0.5, center + width * 0.5)
}

pub fn source_to_package_unclamped(ch: &ChannelInfo, source_value: f64) -> f64 {
    let p0 = f64::from(ch.package_range[0]);
    let p1 = f64::from(ch.package_range[1]);
    let s0 = ch.source_range[0];
    let s1 = ch.source_range[1];
    if (s1 - s0).abs() <= f64::EPSILON {
        return p0;
    }
    let t = (source_value - s0) / (s1 - s0);
    p0 + t * (p1 - p0)
}

pub fn source_window_to_pkg(ch: &ChannelInfo, src_lo: f64, src_hi: f64) -> [f32; 2] {
    let lo_p = source_to_package_unclamped(ch, src_lo);
    let hi_p = source_to_package_unclamped(ch, src_hi).max(lo_p + 1e-4);
    [lo_p as f32, hi_p as f32]
}

pub fn cdf_pos_to_pkg(hist: &[u64], pkg_lo: f64, pkg_hi: f64, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if hist.is_empty() || pkg_hi <= pkg_lo {
        return pkg_lo;
    }
    let i0 = (pkg_lo.floor() as usize).min(hist.len().saturating_sub(1));
    let i1 = (pkg_hi.ceil() as usize).min(hist.len().saturating_sub(1));
    if i1 <= i0 {
        return pkg_lo;
    }
    let total: u64 = hist[i0..=i1].iter().copied().sum();
    if total == 0 {
        return pkg_lo + t * (pkg_hi - pkg_lo);
    }
    let target = t * (total as f64);
    let mut acc = 0.0;
    for (offset, &count) in hist[i0..=i1].iter().enumerate() {
        let next = acc + (count as f64);
        if next >= target && count > 0 {
            let frac = (target - acc) / (count as f64);
            return ((i0 + offset) as f64 + frac).clamp(pkg_lo, pkg_hi);
        }
        acc = next;
    }
    pkg_hi
}

pub fn cdf_pkg_to_pos(hist: &[u64], pkg_lo: f64, pkg_hi: f64, pkg_val: f64) -> f64 {
    if hist.is_empty() || pkg_hi <= pkg_lo {
        return 0.0;
    }
    let i0 = (pkg_lo.floor() as usize).min(hist.len().saturating_sub(1));
    let i1 = (pkg_hi.ceil() as usize).min(hist.len().saturating_sub(1));
    if i1 <= i0 {
        return 0.0;
    }
    let total: u64 = hist[i0..=i1].iter().copied().sum();
    if total == 0 {
        return ((pkg_val - pkg_lo) / (pkg_hi - pkg_lo)).clamp(0.0, 1.0);
    }
    let clamped = pkg_val.clamp(i0 as f64, i1 as f64);
    let idx = clamped.floor() as usize;
    let frac = clamped - (idx as f64);
    let before: u64 = hist[i0..idx].iter().copied().sum();
    let cur = hist.get(idx).copied().unwrap_or(0) as f64;
    ((before as f64 + frac * cur) / (total as f64)).clamp(0.0, 1.0)
}
