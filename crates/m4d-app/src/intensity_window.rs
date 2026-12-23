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

pub fn format_compact_number(val: f64, resolution: Option<f64>) -> String {
    if !val.is_finite() {
        return "—".to_string();
    }
    let context_exp = resolution
        .filter(|r| r.is_finite() && *r > 0.0)
        .map(|r| r.log10().floor() as i32);
    let rounded = match context_exp {
        Some(exp) => {
            let r = round_to_pow10(val, exp);
            if r.is_finite() { r } else { val }
        }
        None => val,
    };
    if rounded == 0.0 {
        return "0".to_string();
    }
    let abs_v = rounded.abs();
    if (1e-7..1e8).contains(&abs_v) {
        let e = abs_v.log10().floor() as i32;
        let max_frac = (7 - e.max(0)).max(0);
        let frac = match context_exp {
            Some(ce) => (-ce).max(0).min(max_frac),
            None => max_frac,
        };
        let adj = round_to_pow10(rounded, -frac);
        if adj == 0.0 {
            return "0".to_string();
        }
        if adj.abs() < 1e8 {
            return trim_fixed_zeros(format!("{adj:.*}", frac as usize));
        }
    }
    format_compact_scientific(rounded, context_exp)
}

fn round_to_pow10(val: f64, exp: i32) -> f64 {
    if exp >= 0 {
        let step = 10f64.powi(exp);
        if !step.is_finite() || step == 0.0 {
            return val;
        }
        (val / step).round() * step
    } else {
        let scale = 10f64.powi(-exp);
        if !scale.is_finite() || scale == 0.0 {
            return val;
        }
        let scaled = val * scale;
        if !scaled.is_finite() {
            return val;
        }
        scaled.round() / scale
    }
}

fn trim_fixed_zeros(mut s: String) -> String {
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        return "0".to_string();
    }
    s
}

fn scale_mantissa(val: f64, exp: i32) -> f64 {
    let p = 10f64.powi(exp);
    if p.is_finite() && p != 0.0 {
        val / p
    } else if exp < 0 {
        val * 1e300 * 10f64.powi(-exp - 300)
    } else {
        val / 1e300 / 10f64.powi(exp - 300)
    }
}

fn format_sci(sign: &str, mantissa: f64, frac: usize, exp: i32) -> String {
    let m_str = trim_fixed_zeros(format!("{mantissa:.frac$}"));
    let (m_out, exp_out) = if m_str == "10" {
        ("1", exp + 1)
    } else {
        (m_str.as_str(), exp)
    };
    let exp_sign = if exp_out >= 0 { '+' } else { '-' };
    format!("{sign}{m_out}e{exp_sign}{}", exp_out.unsigned_abs())
}

fn format_compact_scientific(val: f64, context_exp: Option<i32>) -> String {
    if !val.is_finite() {
        return "—".to_string();
    }
    if val == 0.0 {
        return "0".to_string();
    }
    let sign = if val < 0.0 { "-" } else { "" };
    let abs_v = val.abs();
    let mut exp = abs_v.log10().floor() as i32;
    loop {
        let exp_digits = exp.unsigned_abs().to_string().len() as i32;
        let mantissa_digits = (6 - exp_digits).max(1);
        let target_exp = match context_exp {
            Some(ce) => ce.max(exp - mantissa_digits + 1),
            None => exp - mantissa_digits + 1,
        };
        let rounded = round_to_pow10(abs_v, target_exp);
        if !rounded.is_finite() {
            let mantissa = scale_mantissa(abs_v, exp);
            let frac = (exp - target_exp).clamp(0, (mantissa_digits - 1).max(0)) as usize;
            return format_sci(sign, mantissa, frac, exp);
        }
        if rounded == 0.0 {
            return "0".to_string();
        }
        let next_exp = rounded.log10().floor() as i32;
        if next_exp != exp {
            exp = next_exp;
            continue;
        }
        if (1e-7..1e8).contains(&rounded) {
            let max_frac = (7 - exp.max(0)).max(0);
            let frac = (-target_exp).max(0).min(max_frac);
            return format!(
                "{sign}{}",
                trim_fixed_zeros(format!("{rounded:.*}", frac as usize))
            );
        }
        let mantissa = scale_mantissa(rounded, exp);
        let frac = (exp - target_exp).clamp(0, (mantissa_digits - 1).max(0)) as usize;
        return format_sci(sign, mantissa, frac, exp);
    }
}

pub fn format_channel_readout(ch: &ChannelInfo, src_val: f64) -> String {
    if !src_val.is_finite() {
        return "—".to_string();
    }
    if is_integer_source(ch) {
        format_compact_number(src_val, Some(1.0))
    } else {
        let step = (min_source_width(ch) * 0.1).max(1e-12);
        format_compact_number(src_val, Some(step))
    }
}

pub fn integer_reserve(max_val: f64) -> String {
    if !max_val.is_finite() || max_val < 0.0 {
        return "00000000.".to_string();
    }
    if max_val < 1e8 {
        let digits = (max_val.round() as u64).to_string().len().max(1);
        "0".repeat(digits)
    } else {
        "00000000.".to_string()
    }
}

pub fn channel_value_reserve(ch: &ChannelInfo) -> String {
    let [lo, hi] = if ch.valid_observed_range[0].is_finite()
        && ch.valid_observed_range[1].is_finite()
        && ch.valid_observed_range[1] >= ch.valid_observed_range[0]
    {
        ch.valid_observed_range
    } else if ch.source_range[0].is_finite() && ch.source_range[1].is_finite() {
        ch.source_range
    } else {
        [
            f64::from(ch.package_range[0]),
            f64::from(ch.package_range[1]).max(1.0),
        ]
    };
    let sign = if lo < 0.0 { "-" } else { "" };
    if is_integer_source(ch) {
        let max_abs = lo.abs().max(hi.abs()).round();
        format!("{sign}{}", integer_reserve(max_abs))
    } else {
        format!("{sign}00000000.")
    }
}

pub fn physical_coord_reserve(
    extent_um: f64,
    spacing_um: f64,
    unit: m4d_format::PhysicalUnit,
) -> String {
    let sym = unit.symbol();
    let scale = 1.0 / unit.micrometers_per_unit();
    let ext = (extent_um * scale).abs();
    let sp = (spacing_um * scale).abs();
    let res = (sp * 0.1).max(1e-12);
    if !ext.is_finite() || !res.is_finite() || ext >= 1e8 || (ext > 0.0 && ext < 1e-7) {
        return format!("(00000000. {sym})");
    }
    let hi = (ext + sp).max(res);
    if hi >= 1e8 {
        return format!("(00000000. {sym})");
    }
    let context_exp = res.log10().floor() as i32;
    let hi_exp = hi.max(1.0).log10().floor() as i32;
    let int_digits = if hi >= 1.0 { (hi_exp as usize) + 1 } else { 1 };
    let max_frac = (7 - hi_exp.max(0)).max(0) as usize;
    let frac = ((-context_exp).max(0) as usize).min(max_frac);
    if frac > 0 {
        format!("({}.{} {sym})", "0".repeat(int_digits), "0".repeat(frac))
    } else {
        format!("({} {sym})", "0".repeat(int_digits))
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
