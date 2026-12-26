use crate::error::PackagingError;
use crate::tiff_source::{TiffMetadata, TiffPlaneRef, TiffSampleType};
use m4d_format::PhysicalUnit;

#[derive(Debug, Clone, Copy)]
pub(crate) struct TiffResolution {
    pub value: f64,
    pub unit_is_um: bool,
}

pub(crate) struct SingleFileSpec<'a> {
    pub width: u32,
    pub height: u32,
    pub total_pages: usize,
    pub sample_type: TiffSampleType,
    pub desc: Option<&'a str>,
    pub x_res: Option<TiffResolution>,
    pub y_res: Option<TiffResolution>,
}

#[derive(Default)]
pub(crate) struct DescriptionHints {
    pub channels: Option<u32>,
    pub slices: Option<u32>,
    pub dimension_order: Option<String>,
    pub spacing: Option<[f64; 3]>,
    pub unit: Option<PhysicalUnit>,
    pub time_step: Option<f64>,
    pub labels: Vec<String>,
}

pub(crate) fn build_single_file_layout(
    spec: &SingleFileSpec<'_>,
) -> Result<(TiffMetadata, Vec<TiffPlaneRef>), PackagingError> {
    if spec.width == 0 || spec.height == 0 || spec.total_pages == 0 {
        return Err(PackagingError::InvalidConfig(format!(
            "invalid TIFF geometry ({}x{}, {} pages)",
            spec.width, spec.height, spec.total_pages
        )));
    }
    let hints = parse_description_hints(spec.desc, spec.x_res, spec.y_res);
    let total_pages = spec.total_pages;
    let total_pages_u32 = u32::try_from(total_pages)
        .map_err(|_| PackagingError::InvalidConfig("TIFF page count overflow".into()))?;
    let (size_c, size_z, size_t, order) = if let Some(d) = spec.desc {
        if d.contains("<OME") || d.contains("<Pixels") {
            let pixels = first_xml_element(d, "Pixels").unwrap_or(d);
            let c = extract_xml_u32(pixels, "SizeC").unwrap_or(1).max(1);
            let z = extract_xml_u32(pixels, "SizeZ").unwrap_or(1).max(1);
            let t = extract_xml_u32(pixels, "SizeT").unwrap_or(1).max(1);
            let ord =
                extract_xml_attr(pixels, "DimensionOrder").unwrap_or_else(|| "XYZCT".to_string());
            let prod = (c as usize)
                .checked_mul(z as usize)
                .and_then(|v| v.checked_mul(t as usize));
            if prod == Some(total_pages) {
                (c, z, t, ord)
            } else {
                (1, total_pages_u32, 1, "XYZCT".to_string())
            }
        } else if d.contains("ImageJ=") {
            let c = extract_kv_u32(d, "channels").unwrap_or(1).max(1);
            let z = extract_kv_u32(d, "slices").unwrap_or(1).max(1);
            let t = extract_kv_u32(d, "frames").unwrap_or(1).max(1);
            let prod = (c as usize)
                .checked_mul(z as usize)
                .and_then(|v| v.checked_mul(t as usize));
            if prod == Some(total_pages) {
                (c, z, t, "XYCZT".to_string())
            } else {
                let hc = hints.channels.unwrap_or(1).max(1);
                let hz = hints.slices.unwrap_or(total_pages_u32).max(1);
                if (hc as usize).checked_mul(hz as usize) == Some(total_pages) {
                    (hc, hz, 1, "XYCZT".to_string())
                } else {
                    (1, total_pages_u32, 1, "XYCZT".to_string())
                }
            }
        } else {
            (1, total_pages_u32, 1, "XYZCT".to_string())
        }
    } else {
        (1, total_pages_u32, 1, "XYZCT".to_string())
    };

    let mut plane_map = Vec::with_capacity((size_t * size_c * size_z) as usize);
    for t in 0..size_t {
        for c in 0..size_c {
            for z in 0..size_z {
                let ifd = match order.as_str() {
                    "XYCZT" => (t * size_z + z) * size_c + c,
                    "XYCTZ" => (z * size_t + t) * size_c + c,
                    "XYZTC" => (c * size_t + t) * size_z + z,
                    "XYTCZ" => (z * size_c + c) * size_t + t,
                    "XYTZC" => (c * size_z + z) * size_t + t,
                    _ => (t * size_c + c) * size_z + z,
                } as usize;
                plane_map.push(TiffPlaneRef {
                    file_idx: 0,
                    ifd_idx: ifd.min(total_pages.saturating_sub(1)),
                });
            }
        }
    }

    let has_explicit_labels = hints.labels.len() == size_c as usize;
    let channel_labels = if has_explicit_labels {
        hints.labels
    } else {
        (0..size_c).map(|i| format!("Channel {}", i + 1)).collect()
    };

    Ok((
        TiffMetadata {
            dimensions_xyz: [spec.width, spec.height, size_z],
            timepoint_count: size_t,
            channel_count: size_c,
            channel_labels,
            has_explicit_labels,
            sample_type: spec.sample_type,
            voxel_spacing_micrometers: hints.spacing,
            preferred_unit: hints.unit,
            time_step_seconds: hints.time_step,
        },
        plane_map,
    ))
}

pub(crate) fn parse_description_hints(
    desc: Option<&str>,
    x_res: Option<TiffResolution>,
    y_res: Option<TiffResolution>,
) -> DescriptionHints {
    let Some(d) = desc else {
        return DescriptionHints::default();
    };
    if d.contains("<OME") || d.contains("<Pixels") {
        let pixels = first_xml_element(d, "Pixels").unwrap_or(d);
        let channels = extract_xml_u32(pixels, "SizeC");
        let slices = extract_xml_u32(pixels, "SizeZ");
        let dimension_order =
            extract_xml_attr(pixels, "DimensionOrder").or_else(|| Some("XYZCT".to_string()));
        let px = extract_xml_f64(pixels, "PhysicalSizeX");
        let py = extract_xml_f64(pixels, "PhysicalSizeY");
        let pz = extract_xml_f64(pixels, "PhysicalSizeZ");
        let ux = extract_xml_attr(pixels, "PhysicalSizeXUnit");
        let uy = extract_xml_attr(pixels, "PhysicalSizeYUnit");
        let uz = extract_xml_attr(pixels, "PhysicalSizeZUnit");
        let unit = ux
            .as_deref()
            .and_then(parse_unit_str)
            .or_else(|| uy.as_deref().and_then(parse_unit_str))
            .or_else(|| uz.as_deref().and_then(parse_unit_str));
        let mx = unit_to_um_multiplier_opt(ux.as_deref());
        let my = unit_to_um_multiplier_opt(uy.as_deref());
        let mz = unit_to_um_multiplier_opt(uz.as_deref());
        let spacing = match (px, py, pz, mx, my, mz) {
            (Some(x), Some(y), Some(z), Some(mx), Some(my), Some(mz))
                if x.is_finite()
                    && y.is_finite()
                    && z.is_finite()
                    && x > 0.0
                    && y > 0.0
                    && z > 0.0 =>
            {
                let sp = [x * mx, y * my, z * mz];
                sp.iter().all(|v| v.is_finite() && *v > 0.0).then_some(sp)
            }
            _ => None,
        };
        let dt_unit = extract_xml_attr(pixels, "TimeIncrementUnit");
        let dt_mult = time_unit_to_seconds(dt_unit.as_deref());
        let time_step = extract_xml_f64(pixels, "TimeIncrement")
            .map(|v| v * dt_mult)
            .filter(|&v| v.is_finite() && v > 0.0);
        let labels = extract_ome_channel_names(d);
        return DescriptionHints {
            channels,
            slices,
            dimension_order,
            spacing,
            unit: spacing
                .is_some()
                .then_some(unit.unwrap_or(PhysicalUnit::Micrometer))
                .or(unit),
            time_step,
            labels,
        };
    }
    if d.contains("ImageJ=") {
        let channels = extract_kv_u32(d, "channels");
        let slices = extract_kv_u32(d, "slices");
        let sz = extract_kv_f64(d, "spacing");
        let time_step = extract_kv_f64(d, "finterval").filter(|&v| v.is_finite() && v > 0.0);
        let unit_str = extract_kv_str(d, "unit");
        let unit = unit_str.as_deref().and_then(parse_unit_str);
        let mult_opt = unit_to_um_multiplier_opt(unit_str.as_deref());
        let spacing = match (x_res, y_res, sz, mult_opt) {
            (Some(rx), Some(ry), Some(z), Some(mult))
                if rx.value.is_finite()
                    && ry.value.is_finite()
                    && z.is_finite()
                    && rx.value > 0.0
                    && ry.value > 0.0
                    && z > 0.0 =>
            {
                let x_um = if rx.unit_is_um {
                    rx.value
                } else {
                    rx.value * mult
                };
                let y_um = if ry.unit_is_um {
                    ry.value
                } else {
                    ry.value * mult
                };
                let z_um = z * mult;
                let sp = [x_um, y_um, z_um];
                sp.iter().all(|v| v.is_finite() && *v > 0.0).then_some(sp)
            }
            _ => None,
        };
        return DescriptionHints {
            channels,
            slices,
            dimension_order: Some("XYCZT".to_string()),
            spacing,
            unit,
            time_step,
            labels: Vec::new(),
        };
    }
    DescriptionHints::default()
}

fn first_xml_element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let mut offset = 0usize;
    let needle = format!("<{tag}");
    while let Some(rel) = xml[offset..].find(&needle) {
        let start = offset + rel;
        let after = start + needle.len();
        let boundary_ok = xml
            .as_bytes()
            .get(after)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'>' || *b == b'/');
        if boundary_ok {
            let end = xml[after..].find('>')?;
            return Some(&xml[start..after + end]);
        }
        offset = after;
    }
    None
}

fn extract_xml_attr(xml: &str, name: &str) -> Option<String> {
    let bytes = xml.as_bytes();
    let needle = name.as_bytes();
    let mut offset = 0usize;
    while let Some(rel) = xml[offset..].find(name) {
        let pos = offset + rel;
        let boundary_ok = pos == 0 || {
            let prev = bytes[pos - 1];
            prev.is_ascii_whitespace() || prev == b'<'
        };
        let mut cursor = pos + needle.len();
        if boundary_ok {
            while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < bytes.len() && bytes[cursor] == b'=' {
                cursor += 1;
                while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
                    cursor += 1;
                }
                if cursor < bytes.len() && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
                    let quote = bytes[cursor] as char;
                    let val_start = cursor + 1;
                    let end = xml[val_start..].find(quote)?;
                    return Some(xml[val_start..val_start + end].to_string());
                }
            }
        }
        offset = pos + needle.len();
    }
    None
}

fn extract_xml_u32(xml: &str, name: &str) -> Option<u32> {
    extract_xml_attr(xml, name)?.parse().ok()
}

fn extract_xml_f64(xml: &str, name: &str) -> Option<f64> {
    extract_xml_attr(xml, name)?.parse().ok()
}

fn extract_ome_channel_names(xml: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<Channel") {
        rest = &rest[pos + 8..];
        let Some(end) = rest.find('>') else {
            break;
        };
        let tag = &rest[..end];
        if let Some(name) = extract_xml_attr(tag, "Name")
            && !name.trim().is_empty()
        {
            names.push(name);
        }
        rest = &rest[end + 1..];
    }
    names
}

fn extract_kv_str(text: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}=");
    for line in text.lines() {
        if let Some(rest) = line.trim().strip_prefix(&prefix) {
            return Some(rest.trim().to_string());
        }
    }
    None
}

fn extract_kv_u32(text: &str, key: &str) -> Option<u32> {
    extract_kv_str(text, key)?.parse().ok()
}

fn extract_kv_f64(text: &str, key: &str) -> Option<f64> {
    extract_kv_str(text, key)?.parse().ok()
}

fn parse_unit_str(raw: &str) -> Option<PhysicalUnit> {
    match raw.trim().to_lowercase().as_str() {
        "å" | "Å" | "angstrom" | "angstroms" | "a" => Some(PhysicalUnit::Angstrom),
        "nm" | "nanometer" | "nanometers" | "nanometre" | "nanometres" => {
            Some(PhysicalUnit::Nanometer)
        }
        "um" | "µm" | "μm" | "micron" | "microns" | "micrometer" | "micrometers" | "micrometre"
        | "micrometres" => Some(PhysicalUnit::Micrometer),
        "mm" | "millimeter" | "millimeters" | "millimetre" | "millimetres" => {
            Some(PhysicalUnit::Millimeter)
        }
        "cm" | "centimeter" | "centimeters" | "centimetre" | "centimetres" => {
            Some(PhysicalUnit::Centimeter)
        }
        _ => None,
    }
}

fn unit_to_um_multiplier_opt(raw: Option<&str>) -> Option<f64> {
    let Some(s) = raw else {
        return Some(1.0);
    };
    if matches!(
        s.trim().to_lowercase().as_str(),
        "m" | "meter" | "meters" | "metre" | "metres"
    ) {
        return Some(1e6);
    }
    match parse_unit_str(s)? {
        PhysicalUnit::Angstrom => Some(1e-4),
        PhysicalUnit::Nanometer => Some(1e-3),
        PhysicalUnit::Micrometer => Some(1.0),
        PhysicalUnit::Millimeter => Some(1e3),
        PhysicalUnit::Centimeter => Some(1e4),
    }
}

fn time_unit_to_seconds(raw: Option<&str>) -> f64 {
    let Some(s) = raw else {
        return 1.0;
    };
    match s.trim().to_lowercase().as_str() {
        "ps" | "picosecond" | "picoseconds" => 1e-12,
        "ns" | "nanosecond" | "nanoseconds" => 1e-9,
        "us" | "µs" | "μs" | "microsecond" | "microseconds" => 1e-6,
        "ms" | "millisecond" | "milliseconds" => 1e-3,
        "s" | "sec" | "second" | "seconds" => 1.0,
        "min" | "minute" | "minutes" => 60.0,
        "h" | "hr" | "hour" | "hours" => 3600.0,
        _ => 1.0,
    }
}
