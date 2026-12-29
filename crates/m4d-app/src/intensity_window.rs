use m4d_format::ChannelInfo;

pub fn is_integer_source(ch: &ChannelInfo) -> bool {
    ch.source_type != "f32" && ch.source_type != "f64"
}

pub fn observed_source_range(ch: &ChannelInfo, hist: &[u64]) -> [f64; 2] {
    ch.observed_source_range(hist)
}

pub fn observed_package_range(ch: &ChannelInfo, hist: &[u64]) -> [f64; 2] {
    ch.observed_package_range(hist)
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

pub const MIN_CONTRAST: f64 = 0.004;

pub fn min_source_width(ch: &ChannelInfo) -> f64 {
    let p_span = f64::from(ch.package_range[1].saturating_sub(ch.package_range[0])).max(1.0);
    let s_span = (ch.source_range[1] - ch.source_range[0]).abs();
    let step = if s_span.is_finite() && s_span > 0.0 {
        (s_span / p_span).max(f64::MIN_POSITIVE)
    } else {
        1e-6
    };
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
    let domain = (b - a).max(f64::MIN_POSITIVE);
    let mid_obs = (a + b) * 0.5;
    let min_w = min_source_width(ch);
    let low = ch.package_to_source(f64::from(win_low_pkg));
    let high = ch.package_to_source(f64::from(win_high_pkg));
    let width = (high - low).max(min_w);
    let center = (low + high) * 0.5;
    let sign = if inverted { -1.0 } else { 1.0 };
    let brightness_pct = sign * ((mid_obs - center) / (0.5 * domain)) * 100.0;
    let contrast = domain / width;
    let max_contrast = (domain / min_w).max(1.0);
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
) -> Option<[f32; 2]> {
    if !new_brightness_pct.is_finite() {
        return None;
    }
    let [a, b] = observed_source_range(ch, hist);
    let domain = (b - a).max(f64::MIN_POSITIVE);
    let mid_obs = (a + b) * 0.5;
    let low = ch.package_to_source(f64::from(win_low_pkg));
    let high = ch.package_to_source(f64::from(win_high_pkg));
    let width = (high - low).max(min_source_width(ch));
    let sign = if inverted { -1.0 } else { 1.0 };
    let center = mid_obs - sign * (new_brightness_pct / 100.0) * (0.5 * domain);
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
) -> Option<[f32; 2]> {
    if !new_contrast.is_finite() || new_contrast <= 0.0 {
        return None;
    }
    let [a, b] = observed_source_range(ch, hist);
    let domain = (b - a).max(f64::MIN_POSITIVE);
    let low = ch.package_to_source(f64::from(win_low_pkg));
    let high = ch.package_to_source(f64::from(win_high_pkg));
    let center = (low + high) * 0.5;
    let min_w = min_source_width(ch);
    let width = (domain / new_contrast.max(MIN_CONTRAST)).max(min_w);
    source_window_to_pkg(ch, center - width * 0.5, center + width * 0.5)
}

pub fn contrast_from_slider_pos(t: f64, max_contrast: f64) -> f64 {
    if !t.is_finite() {
        return 1.0;
    }
    let t = t.clamp(0.0, 1.0);
    let m = if max_contrast.is_finite() {
        max_contrast.max(1.0)
    } else {
        1.0
    };
    if t <= 0.5 {
        MIN_CONTRAST + (1.0 - MIN_CONTRAST) * (2.0 * t)
    } else if m <= 1.0 + 1e-12 {
        1.0
    } else {
        let k = 1.0 - 1.0 / m;
        1.0 / (1.0 - k * (2.0 * t - 1.0)).max(1.0 / m)
    }
}

pub fn slider_pos_from_contrast(contrast: f64, max_contrast: f64) -> f64 {
    if contrast.is_nan() || contrast <= MIN_CONTRAST {
        return 0.0;
    }
    if !contrast.is_finite() {
        return 1.0;
    }
    if contrast <= 1.0 {
        (0.5 * (contrast - MIN_CONTRAST) / (1.0 - MIN_CONTRAST)).clamp(0.0, 0.5)
    } else if !max_contrast.is_finite() || max_contrast <= 1.0 + 1e-12 {
        0.5
    } else {
        (0.5 + 0.5 * (1.0 - 1.0 / contrast) / (1.0 - 1.0 / max_contrast)).clamp(0.5, 1.0)
    }
}

pub fn format_contrast(c: f64) -> String {
    if !c.is_finite() || c <= 0.0 {
        return "—".to_string();
    }
    if !(0.001..1e6).contains(&c) {
        return format!("{}×", format_compact_number(c, None));
    }
    if c < 0.1 {
        format!("{c:.3}×")
    } else if c < 100.0 {
        format!("{c:.2}×")
    } else if c < 1000.0 {
        format!("{c:.1}×")
    } else {
        format!("{c:.0}×")
    }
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

pub fn source_window_to_pkg(ch: &ChannelInfo, src_lo: f64, src_hi: f64) -> Option<[f32; 2]> {
    if !src_lo.is_finite() || !src_hi.is_finite() {
        return None;
    }
    let lo_p = source_to_package_unclamped(ch, src_lo) as f32;
    let hi_p = source_to_package_unclamped(ch, src_hi) as f32;
    if !lo_p.is_finite() || !hi_p.is_finite() {
        return None;
    }
    let min_hi = (lo_p + (lo_p.abs() * 1e-5).max(1e-4)).max(lo_p.next_up());
    if !min_hi.is_finite() {
        return None;
    }
    Some([lo_p, hi_p.max(min_hi)])
}

#[derive(Debug, Clone)]
pub struct HistogramScale {
    obs_pkg_lo: f64,
    obs_pkg_hi: f64,
    positions: Vec<f64>,
}

impl HistogramScale {
    pub fn build(hist: &[u64], obs_pkg_lo: f64, obs_pkg_hi: f64) -> Self {
        let lo = if obs_pkg_lo.is_finite() {
            obs_pkg_lo
        } else {
            0.0
        };
        let hi = if obs_pkg_hi.is_finite() && obs_pkg_hi > lo {
            obs_pkg_hi
        } else {
            lo + 1.0
        };
        if hist.is_empty()
            || !obs_pkg_lo.is_finite()
            || !obs_pkg_hi.is_finite()
            || obs_pkg_hi <= obs_pkg_lo
        {
            return Self {
                obs_pkg_lo: lo,
                obs_pkg_hi: hi,
                positions: vec![0.0, 1.0],
            };
        }
        let i0 = (lo.max(0.0).floor() as usize).min(hist.len() - 1);
        let i1 = (hi.max(0.0).ceil() as usize).min(hist.len() - 1).max(i0);
        let steps = i1 - i0 + 1;
        let mut positions = vec![0.0f64; steps + 1];
        let mut total = 0.0f64;
        for idx in 0..steps {
            total += (hist[i0 + idx] as f64).sqrt();
            positions[idx + 1] = total;
        }
        let steps_f = steps as f64;
        if total > 0.0 {
            for (idx, slot) in positions.iter_mut().enumerate().take(steps).skip(1) {
                *slot = 0.1 * (idx as f64 / steps_f) + 0.9 * (*slot / total);
            }
        } else {
            for (idx, slot) in positions.iter_mut().enumerate().take(steps).skip(1) {
                *slot = idx as f64 / steps_f;
            }
        }
        positions[steps] = 1.0;
        Self {
            obs_pkg_lo: lo,
            obs_pkg_hi: hi,
            positions,
        }
    }

    pub fn pkg_to_pos(&self, pkg_val: f64) -> f64 {
        if !pkg_val.is_finite() {
            return 0.0;
        }
        let span = self.obs_pkg_hi - self.obs_pkg_lo;
        if span <= 0.0 {
            return 0.0;
        }
        let steps = self.positions.len().saturating_sub(1);
        if steps == 0 {
            return 0.0;
        }
        let norm = ((pkg_val - self.obs_pkg_lo) / span).clamp(0.0, 1.0);
        let offset = norm * (steps as f64);
        let idx = (offset.floor() as usize).min(steps - 1);
        let frac = offset - (idx as f64);
        (self.positions[idx] + frac * (self.positions[idx + 1] - self.positions[idx]))
            .clamp(0.0, 1.0)
    }

    pub fn pos_to_pkg(&self, pos: f64) -> f64 {
        if !pos.is_finite() {
            return self.obs_pkg_lo;
        }
        let steps = self.positions.len().saturating_sub(1);
        if steps == 0 {
            return self.obs_pkg_lo;
        }
        let p = pos.clamp(0.0, 1.0);
        let mut lo = 0usize;
        let mut hi = steps;
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if self.positions[mid] <= p {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let denom = self.positions[hi] - self.positions[lo];
        let frac = if denom > 0.0 {
            ((p - self.positions[lo]) / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let norm = ((lo as f64) + frac) / (steps as f64);
        self.obs_pkg_lo + norm * (self.obs_pkg_hi - self.obs_pkg_lo)
    }
}
