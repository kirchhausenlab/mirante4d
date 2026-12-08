use crate::error::PackagingError;
use m4d_format::{IntensityType, PhysicalUnit};
use std::collections::VecDeque;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;

const MAX_OPEN_TIFF_FDS: usize = 32;
const MAX_CACHED_MULTIPAGE_DECODERS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TiffSampleType {
    U8,
    I8,
    U16,
    I16,
    F32,
}

impl TiffSampleType {
    pub fn label(self) -> &'static str {
        match self {
            Self::U8 => "u8",
            Self::I8 => "i8",
            Self::U16 => "u16",
            Self::I16 => "i16",
            Self::F32 => "f32",
        }
    }

    pub fn recommended_intensity(self) -> IntensityType {
        match self {
            Self::U8 | Self::I8 => IntensityType::U8,
            Self::U16 | Self::I16 | Self::F32 => IntensityType::U16,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TiffPlaneRef {
    pub file_idx: usize,
    pub ifd_idx: usize,
}

#[derive(Debug, Clone)]
pub struct TiffMetadata {
    pub dimensions_xyz: [u32; 3],
    pub timepoint_count: u32,
    pub channel_count: u32,
    pub channel_labels: Vec<String>,
    pub sample_type: TiffSampleType,
    pub voxel_spacing_micrometers: Option<[f64; 3]>,
    pub preferred_unit: Option<PhysicalUnit>,
    pub time_step_seconds: Option<f64>,
}

pub struct TiffSource {
    files: Vec<PathBuf>,
    metadata: TiffMetadata,
    plane_map: Vec<TiffPlaneRef>,
    pages_per_file: usize,
    decoder_pool: TiffDecoderPool,
}

struct CachedTiffDecoder {
    file_idx: usize,
    decoder: Decoder<BufReader<File>>,
    current_ifd: usize,
}

struct TiffPoolInner {
    open_count: usize,
    idle: VecDeque<CachedTiffDecoder>,
}

struct TiffDecoderPool {
    inner: Mutex<TiffPoolInner>,
    cv: Condvar,
}

impl TiffDecoderPool {
    fn new() -> Self {
        Self {
            inner: Mutex::new(TiffPoolInner {
                open_count: 0,
                idle: VecDeque::new(),
            }),
            cv: Condvar::new(),
        }
    }

    fn acquire_slot(&self) -> TiffSlotPermit<'_> {
        let mut inner = self.inner.lock().expect("tiff pool");
        loop {
            if inner.open_count < MAX_OPEN_TIFF_FDS {
                inner.open_count += 1;
                return TiffSlotPermit {
                    pool: self,
                    active: true,
                };
            }
            if let Some(evicted) = inner.idle.pop_front() {
                drop(evicted);
                return TiffSlotPermit {
                    pool: self,
                    active: true,
                };
            }
            inner = self.cv.wait(inner).expect("tiff pool wait");
        }
    }

    fn checkout_multipage(
        &self,
        file_idx: usize,
        path: &Path,
        target_ifd: usize,
    ) -> Result<(TiffSlotPermit<'_>, Decoder<BufReader<File>>, usize), PackagingError> {
        {
            let mut inner = self.inner.lock().expect("tiff pool");
            loop {
                let best_pos = inner
                    .idle
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.file_idx == file_idx)
                    .min_by_key(|(_, e)| {
                        if e.current_ifd <= target_ifd {
                            (0u8, target_ifd - e.current_ifd)
                        } else {
                            (1u8, e.current_ifd - target_ifd)
                        }
                    })
                    .map(|(pos, _)| pos);
                if let Some(pos) = best_pos {
                    let entry = inner.idle.remove(pos).unwrap();
                    let permit = TiffSlotPermit {
                        pool: self,
                        active: true,
                    };
                    return Ok((permit, entry.decoder, entry.current_ifd));
                }
                if inner.open_count < MAX_OPEN_TIFF_FDS {
                    inner.open_count += 1;
                    break;
                }
                if let Some(evicted) = inner.idle.pop_front() {
                    drop(evicted);
                    break;
                }
                inner = self.cv.wait(inner).expect("tiff pool wait");
            }
        }
        let permit = TiffSlotPermit {
            pool: self,
            active: true,
        };
        let dec = open_decoder(path)?;
        Ok((permit, dec, 0))
    }

    fn release_multipage(
        &self,
        mut permit: TiffSlotPermit<'_>,
        file_idx: usize,
        decoder: Decoder<BufReader<File>>,
        current_ifd: usize,
    ) {
        permit.active = false;
        let mut inner = self.inner.lock().expect("tiff pool");
        if inner.idle.len() < MAX_CACHED_MULTIPAGE_DECODERS {
            inner.idle.push_back(CachedTiffDecoder {
                file_idx,
                decoder,
                current_ifd,
            });
        } else {
            drop(decoder);
            inner.open_count = inner.open_count.saturating_sub(1);
        }
        self.cv.notify_one();
    }
}

struct TiffSlotPermit<'a> {
    pool: &'a TiffDecoderPool,
    active: bool,
}

impl Drop for TiffSlotPermit<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut inner = self.pool.inner.lock().expect("tiff pool");
            inner.open_count = inner.open_count.saturating_sub(1);
            self.pool.cv.notify_one();
        }
    }
}

impl TiffSource {
    pub fn open(files: Vec<PathBuf>) -> Result<Self, PackagingError> {
        if files.is_empty() {
            return Err(PackagingError::UnsupportedSource("no TIFF files".into()));
        }
        let first_path = &files[0];
        let mut dec = open_decoder(first_path)?;
        let (width, height) = dec.dimensions().map_err(|e| PackagingError::Tiff {
            path: first_path.clone(),
            message: e.to_string(),
        })?;
        let sample_type = detect_sample_type(&mut dec, first_path)?;
        let desc = dec.get_tag_ascii_string(Tag::ImageDescription).ok();
        let x_res = read_tiff_resolution_um(&mut dec, Tag::XResolution);
        let y_res = read_tiff_resolution_um(&mut dec, Tag::YResolution);

        let pages_first = count_ifds(&mut dec);

        if files.len() == 1 {
            let (meta, plane_map) = build_single_file_layout(&SingleFileSpec {
                width,
                height,
                total_pages: pages_first,
                sample_type,
                desc: desc.as_deref(),
                x_res,
                y_res,
            })?;
            return Ok(Self {
                files,
                metadata: meta,
                plane_map,
                pages_per_file: pages_first,
                decoder_pool: TiffDecoderPool::new(),
            });
        }

        let mut per_file_pages = Vec::with_capacity(files.len());
        per_file_pages.push(pages_first);
        for p in &files[1..] {
            let mut d = open_decoder(p)?;
            let (w, h) = d.dimensions().map_err(|e| PackagingError::Tiff {
                path: p.clone(),
                message: e.to_string(),
            })?;
            if w != width || h != height {
                return Err(PackagingError::Tiff {
                    path: p.clone(),
                    message: format!("dimension mismatch ({w}x{h} != {width}x{height})"),
                });
            }
            per_file_pages.push(count_ifds(&mut d));
        }

        let uniform_pages = per_file_pages.iter().all(|&n| n == pages_first);
        if !uniform_pages {
            return Err(PackagingError::Tiff {
                path: first_path.clone(),
                message: "inconsistent page count across TIFF sequence".into(),
            });
        }

        let hints = parse_description_hints(desc.as_deref(), x_res, y_res);

        let (channel_count, nz, nt, plane_map) = if pages_first == 1 {
            let nz = files.len() as u32;
            let map = (0..files.len())
                .map(|file_idx| TiffPlaneRef {
                    file_idx,
                    ifd_idx: 0,
                })
                .collect();
            (1u32, nz, 1u32, map)
        } else {
            let c = hints.channels.unwrap_or(1).max(1);
            let z = if let Some(oz) = hints.slices
                && oz * c == pages_first as u32
            {
                oz
            } else {
                (pages_first as u32 / c).max(1)
            };
            let nt = files.len() as u32;
            let mut map = Vec::with_capacity((nt * c * z) as usize);
            for t in 0..nt {
                for ch in 0..c {
                    for zi in 0..z {
                        let ifd = (zi * c + ch) as usize;
                        map.push(TiffPlaneRef {
                            file_idx: t as usize,
                            ifd_idx: ifd,
                        });
                    }
                }
            }
            (c, z, nt, map)
        };

        let channel_labels = if hints.labels.len() == channel_count as usize {
            hints.labels
        } else {
            (0..channel_count)
                .map(|i| format!("Channel {}", i + 1))
                .collect()
        };

        Ok(Self {
            files,
            metadata: TiffMetadata {
                dimensions_xyz: [width, height, nz],
                timepoint_count: nt,
                channel_count,
                channel_labels,
                sample_type,
                voxel_spacing_micrometers: hints.spacing,
                preferred_unit: hints.unit,
                time_step_seconds: hints.time_step,
            },
            plane_map,
            pages_per_file: pages_first,
            decoder_pool: TiffDecoderPool::new(),
        })
    }

    pub fn metadata(&self) -> &TiffMetadata {
        &self.metadata
    }

    pub fn read_plane_f32(&self, t: u32, c: u32, z: u32) -> Result<Vec<f32>, PackagingError> {
        let nc = self.metadata.channel_count as usize;
        let nz = self.metadata.dimensions_xyz[2] as usize;
        let idx = ((t as usize) * nc + (c as usize)) * nz + (z as usize);
        let pref = &self.plane_map[idx];
        let path = &self.files[pref.file_idx];
        let target_ifd = pref.ifd_idx;

        if self.pages_per_file <= 1 {
            let _permit = self.decoder_pool.acquire_slot();
            let mut dec = open_decoder(path)?;
            let result = dec.read_image().map_err(|e| PackagingError::Tiff {
                path: path.clone(),
                message: e.to_string(),
            })?;
            return decode_result_to_f32(result, path);
        }

        let (permit, mut dec, cur_ifd) =
            self.decoder_pool
                .checkout_multipage(pref.file_idx, path, target_ifd)?;
        let read_res = (|| -> Result<DecodingResult, PackagingError> {
            if cur_ifd != target_ifd {
                dec.seek_to_image(target_ifd)
                    .map_err(|e| PackagingError::Tiff {
                        path: path.clone(),
                        message: e.to_string(),
                    })?;
            }
            dec.read_image().map_err(|e| PackagingError::Tiff {
                path: path.clone(),
                message: e.to_string(),
            })
        })();
        match read_res {
            Ok(result) => {
                self.decoder_pool
                    .release_multipage(permit, pref.file_idx, dec, target_ifd);
                decode_result_to_f32(result, path)
            }
            Err(err) => {
                drop(dec);
                drop(permit);
                Err(err)
            }
        }
    }

    pub fn read_band_f32(
        &self,
        t: u32,
        c: u32,
        z: u32,
        y_start: u32,
        y_end: u32,
    ) -> Result<Vec<f32>, PackagingError> {
        let full = self.read_plane_f32(t, c, z)?;
        let w = self.metadata.dimensions_xyz[0] as usize;
        let s = (y_start as usize) * w;
        let e = (y_end as usize) * w;
        Ok(full[s..e.min(full.len())].to_vec())
    }
}

fn open_decoder(path: &Path) -> Result<Decoder<BufReader<File>>, PackagingError> {
    let file = File::open(path).map_err(|e| PackagingError::io(path, e))?;
    let mut dec = Decoder::new(BufReader::new(file)).map_err(|e| PackagingError::Tiff {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    dec = dec.with_limits(Limits::unlimited());
    Ok(dec)
}

fn count_ifds(dec: &mut Decoder<BufReader<File>>) -> usize {
    let mut n = 1usize;
    while dec.more_images() {
        if dec.next_image().is_err() {
            break;
        }
        n += 1;
    }
    let _ = dec.seek_to_image(0);
    n
}

fn detect_sample_type(
    dec: &mut Decoder<BufReader<File>>,
    path: &Path,
) -> Result<TiffSampleType, PackagingError> {
    let ct = dec.colortype().map_err(|e| PackagingError::Tiff {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    let sample_fmt = dec.get_tag_u32(Tag::SampleFormat).unwrap_or(1);
    match ct {
        tiff::ColorType::Gray(8) => Ok(if sample_fmt == 2 {
            TiffSampleType::I8
        } else {
            TiffSampleType::U8
        }),
        tiff::ColorType::Gray(16) => Ok(if sample_fmt == 2 {
            TiffSampleType::I16
        } else {
            TiffSampleType::U16
        }),
        tiff::ColorType::Gray(32) if sample_fmt == 3 => Ok(TiffSampleType::F32),
        other => Err(PackagingError::Tiff {
            path: path.to_path_buf(),
            message: format!("unsupported TIFF color type {other:?} (sample format {sample_fmt})"),
        }),
    }
}

fn decode_result_to_f32(res: DecodingResult, path: &Path) -> Result<Vec<f32>, PackagingError> {
    match res {
        DecodingResult::U8(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::I8(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::U16(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::I16(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::F32(v) => Ok(v),
        _ => Err(PackagingError::Tiff {
            path: path.to_path_buf(),
            message: "unsupported decoded TIFF sample type".into(),
        }),
    }
}

fn read_tiff_resolution_um(dec: &mut Decoder<BufReader<File>>, tag: Tag) -> Option<f64> {
    let val = dec.get_tag(tag).ok()?;
    let px_per_unit = match val {
        tiff::decoder::ifd::Value::Rational(num, den) if den > 0 => f64::from(num) / f64::from(den),
        _ => return None,
    };
    if px_per_unit <= 0.0 || !px_per_unit.is_finite() {
        return None;
    }
    let unit = dec.get_tag_u32(Tag::ResolutionUnit).unwrap_or(1);
    match unit {
        2 => Some(25_400.0 / px_per_unit),
        3 => Some(10_000.0 / px_per_unit),
        _ => Some(1.0 / px_per_unit),
    }
}

struct SingleFileSpec<'a> {
    width: u32,
    height: u32,
    total_pages: usize,
    sample_type: TiffSampleType,
    desc: Option<&'a str>,
    x_res: Option<f64>,
    y_res: Option<f64>,
}

#[derive(Default)]
struct DescriptionHints {
    channels: Option<u32>,
    slices: Option<u32>,
    spacing: Option<[f64; 3]>,
    unit: Option<PhysicalUnit>,
    time_step: Option<f64>,
    labels: Vec<String>,
}

fn build_single_file_layout(
    spec: &SingleFileSpec<'_>,
) -> Result<(TiffMetadata, Vec<TiffPlaneRef>), PackagingError> {
    let hints = parse_description_hints(spec.desc, spec.x_res, spec.y_res);
    let total_pages = spec.total_pages;
    let (size_c, size_z, size_t, order) = if let Some(d) = spec.desc {
        if d.contains("<OME") || d.contains("<Pixels") {
            let c = extract_xml_u32(d, "SizeC").unwrap_or(1).max(1);
            let z = extract_xml_u32(d, "SizeZ").unwrap_or(1).max(1);
            let t = extract_xml_u32(d, "SizeT").unwrap_or(1).max(1);
            let ord = extract_xml_attr(d, "DimensionOrder").unwrap_or_else(|| "XYZCT".to_string());
            if (c as usize) * (z as usize) * (t as usize) == total_pages {
                (c, z, t, ord)
            } else {
                (1, total_pages as u32, 1, "XYZCT".to_string())
            }
        } else if d.contains("ImageJ=") {
            let c = extract_kv_u32(d, "channels").unwrap_or(1).max(1);
            let z = extract_kv_u32(d, "slices").unwrap_or(1).max(1);
            let t = extract_kv_u32(d, "frames").unwrap_or(1).max(1);
            if (c as usize) * (z as usize) * (t as usize) == total_pages {
                (c, z, t, "XYCZT".to_string())
            } else {
                (
                    hints.channels.unwrap_or(1),
                    hints.slices.unwrap_or(total_pages as u32),
                    1,
                    "XYCZT".to_string(),
                )
            }
        } else {
            (1, total_pages as u32, 1, "XYZCT".to_string())
        }
    } else {
        (1, total_pages as u32, 1, "XYZCT".to_string())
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

fn parse_description_hints(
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
