use crate::error::PackagingError;
use crate::tiff_source::{TiffMetadata, TiffPlaneRef, TiffSampleType};
use m4d_format::PhysicalUnit;

pub(crate) struct SingleFileSpec<'a> {
    pub width: u32,
    pub height: u32,
    pub total_pages: usize,
    pub sample_type: TiffSampleType,
    pub desc: Option<&'a str>,
    pub x_res: Option<f64>,
    pub y_res: Option<f64>,
}

#[derive(Default)]
pub(crate) struct DescriptionHints {
    pub channels: Option<u32>,
    pub slices: Option<u32>,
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
            let c = extract_xml_u32(d, "SizeC").unwrap_or(1).max(1);
            let z = extract_xml_u32(d, "SizeZ").unwrap_or(1).max(1);
            let t = extract_xml_u32(d, "SizeT").unwrap_or(1).max(1);
            let ord = extract_xml_attr(d, "DimensionOrder").unwrap_or_else(|| "XYZCT".to_string());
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

    let channel_labels = if hints.labels.len() == size_c as usize {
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
    x_res: Option<f64>,
    y_res: Option<f64>,
) -> DescriptionHints {
    let Some(d) = desc else {
        return DescriptionHints::default();
    };
    if d.contains("<OME") || d.contains("<Pixels") {
        let channels = extract_xml_u32(d, "SizeC");
        let slices = extract_xml_u32(d, "SizeZ");
        let px = extract_xml_f64(d, "PhysicalSizeX");
        let py = extract_xml_f64(d, "PhysicalSizeY");
        let pz = extract_xml_f64(d, "PhysicalSizeZ");
        let ux = extract_xml_attr(d, "PhysicalSizeXUnit");
        let unit = ux.as_deref().and_then(parse_unit_str);
        let mult = unit_to_um_multiplier(ux.as_deref());
        let spacing = match (px, py, pz) {
            (Some(x), Some(y), Some(z)) if x > 0.0 && y > 0.0 && z > 0.0 => {
                Some([x * mult, y * mult, z * mult])
            }
            _ => None,
        };
        let time_step = extract_xml_f64(d, "TimeIncrement").filter(|&v| v > 0.0);
        let labels = extract_ome_channel_names(d);
        return DescriptionHints {
            channels,
            slices,
            spacing,
            unit: unit.or(Some(PhysicalUnit::Micrometer)),
            time_step,
            labels,
        };
    }
    if d.contains("ImageJ=") {
        let channels = extract_kv_u32(d, "channels");
        let slices = extract_kv_u32(d, "slices");
        let sz = extract_kv_f64(d, "spacing");
        let time_step = extract_kv_f64(d, "finterval").filter(|&v| v > 0.0);
        let unit_str = extract_kv_str(d, "unit");
        let unit = unit_str.as_deref().and_then(parse_unit_str);
        let mult = unit_to_um_multiplier(unit_str.as_deref());
        let spacing = match (x_res, y_res, sz) {
            (Some(x), Some(y), Some(z)) if x > 0.0 && y > 0.0 && z > 0.0 => Some([x, y, z * mult]),
            _ => None,
        };
        return DescriptionHints {
            channels,
            slices,
            spacing,
            unit,
            time_step,
            labels: Vec::new(),
        };
    }
    DescriptionHints::default()
}

fn extract_xml_attr(xml: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = xml.find(&needle)? + needle.len();
    let end = xml[start..].find('"')?;
    Some(xml[start..start + end].to_string())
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
    match raw.trim().to_ascii_lowercase().as_str() {
        "nm" | "nanometer" | "nanometers" => Some(PhysicalUnit::Nanometer),
        "um" | "µm" | "μm" | "micron" | "microns" | "micrometer" | "micrometers" => {
            Some(PhysicalUnit::Micrometer)
        }
        "mm" | "millimeter" | "millimeters" => Some(PhysicalUnit::Millimeter),
        _ => None,
    }
}

fn unit_to_um_multiplier(raw: Option<&str>) -> f64 {
    match raw.and_then(parse_unit_str) {
        Some(PhysicalUnit::Nanometer) => 1e-3,
        Some(PhysicalUnit::Millimeter) => 1e3,
        _ => 1.0,
    }
}
