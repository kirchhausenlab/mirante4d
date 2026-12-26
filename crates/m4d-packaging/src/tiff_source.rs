use crate::error::PackagingError;
use crate::tiff_band::read_band_from_decoder;
use crate::tiff_meta::{
    SingleFileSpec, TiffResolution, build_single_file_layout, parse_description_hints,
};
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
    F16,
    F32,
}

impl TiffSampleType {
    pub fn label(self) -> &'static str {
        match self {
            Self::U8 => "u8",
            Self::I8 => "i8",
            Self::U16 => "u16",
            Self::I16 => "i16",
            Self::F16 => "f16",
            Self::F32 => "f32",
        }
    }

    pub fn recommended_intensity(self) -> IntensityType {
        match self {
            Self::U8 | Self::I8 => IntensityType::U8,
            Self::U16 | Self::I16 | Self::F16 | Self::F32 => IntensityType::U16,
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
    pub has_explicit_labels: bool,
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
        if width == 0 || height == 0 {
            return Err(PackagingError::Tiff {
                path: first_path.clone(),
                message: format!("invalid TIFF dimensions ({width}x{height})"),
            });
        }
        let sample_type = detect_sample_type(&mut dec, first_path)?;
        let desc = dec.get_tag_ascii_string(Tag::ImageDescription).ok();
        let x_res = read_tiff_resolution(&mut dec, Tag::XResolution);
        let y_res = read_tiff_resolution(&mut dec, Tag::YResolution);

        let pages_first = count_ifds(&mut dec, first_path)?;
        if pages_first == 0 {
            return Err(PackagingError::Tiff {
                path: first_path.clone(),
                message: "TIFF contains zero pages".into(),
            });
        }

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
            detect_sample_type(&mut d, p)?;
            per_file_pages.push(count_ifds(&mut d, p)?);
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
            let pages_u32 = u32::try_from(pages_first).map_err(|_| PackagingError::Tiff {
                path: first_path.clone(),
                message: format!("TIFF page count overflow ({pages_first})"),
            })?;
            let (c, z) = if let Some(hc) = hints.channels
                && hc >= 1
                && pages_u32.is_multiple_of(hc)
            {
                let hz = hints
                    .slices
                    .filter(|&oz| oz >= 1 && oz.checked_mul(hc) == Some(pages_u32))
                    .unwrap_or(pages_u32 / hc);
                (hc, hz)
            } else {
                (1u32, pages_u32)
            };
            let nt = u32::try_from(files.len()).map_err(|_| PackagingError::Tiff {
                path: first_path.clone(),
                message: "TIFF sequence length overflow".into(),
            })?;
            let z_faster_than_c = hints
                .dimension_order
                .as_deref()
                .is_some_and(|ord| matches!(ord, "XYZCT" | "XYZTC" | "XYTZC"));
            let mut map = Vec::with_capacity((nt as usize) * (c as usize) * (z as usize));
            for t in 0..nt {
                for ch in 0..c {
                    for zi in 0..z {
                        let ifd = if z_faster_than_c {
                            (ch * z + zi) as usize
                        } else {
                            (zi * c + ch) as usize
                        };
                        map.push(TiffPlaneRef {
                            file_idx: t as usize,
                            ifd_idx: ifd,
                        });
                    }
                }
            }
            (c, z, nt, map)
        };

        let has_explicit_labels = hints.labels.len() == channel_count as usize;
        let channel_labels = if has_explicit_labels {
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
                has_explicit_labels,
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

    fn plane_ref(&self, t: u32, c: u32, z: u32) -> Result<&TiffPlaneRef, PackagingError> {
        if t >= self.metadata.timepoint_count
            || c >= self.metadata.channel_count
            || z >= self.metadata.dimensions_xyz[2]
        {
            return Err(PackagingError::Tiff {
                path: self.files[0].clone(),
                message: format!(
                    "plane index (t={t}, c={c}, z={z}) out of bounds (T={}, C={}, Z={})",
                    self.metadata.timepoint_count,
                    self.metadata.channel_count,
                    self.metadata.dimensions_xyz[2]
                ),
            });
        }
        let nc = self.metadata.channel_count as usize;
        let nz = self.metadata.dimensions_xyz[2] as usize;
        let idx = ((t as usize) * nc + (c as usize)) * nz + (z as usize);
        Ok(&self.plane_map[idx])
    }

    fn with_decoder<T>(
        &self,
        pref: &TiffPlaneRef,
        f: impl FnOnce(&mut Decoder<BufReader<File>>, &Path) -> Result<T, PackagingError>,
    ) -> Result<T, PackagingError> {
        let path = &self.files[pref.file_idx];
        let target_ifd = pref.ifd_idx;
        if self.pages_per_file <= 1 {
            let _permit = self.decoder_pool.acquire_slot();
            let mut dec = open_decoder(path)?;
            f(&mut dec, path)
        } else {
            let (permit, mut dec, cur_ifd) =
                self.decoder_pool
                    .checkout_multipage(pref.file_idx, path, target_ifd)?;
            let res = (|| -> Result<T, PackagingError> {
                if cur_ifd != target_ifd {
                    dec.seek_to_image(target_ifd)
                        .map_err(|e| PackagingError::Tiff {
                            path: path.clone(),
                            message: e.to_string(),
                        })?;
                }
                f(&mut dec, path)
            })();
            match res {
                Ok(val) => {
                    self.decoder_pool
                        .release_multipage(permit, pref.file_idx, dec, target_ifd);
                    Ok(val)
                }
                Err(err) => {
                    drop(dec);
                    drop(permit);
                    Err(err)
                }
            }
        }
    }

    pub fn read_plane_f32(&self, t: u32, c: u32, z: u32) -> Result<Vec<f32>, PackagingError> {
        let pref = self.plane_ref(t, c, z)?;
        let path = &self.files[pref.file_idx];
        let target_ifd = pref.ifd_idx;
        let expected_pixels = (self.metadata.dimensions_xyz[0] as usize)
            .checked_mul(self.metadata.dimensions_xyz[1] as usize)
            .ok_or_else(|| PackagingError::Tiff {
                path: path.clone(),
                message: "plane pixel count overflow".into(),
            })?;

        let result = self.with_decoder(pref, |dec, p| {
            dec.read_image().map_err(|e| PackagingError::Tiff {
                path: p.to_path_buf(),
                message: e.to_string(),
            })
        })?;
        let decoded = decode_result_to_f32(result, path)?;
        if decoded.len() != expected_pixels {
            return Err(PackagingError::Tiff {
                path: path.clone(),
                message: format!(
                    "IFD {target_ifd} decoded {} pixels, expected {expected_pixels} ({}x{})",
                    decoded.len(),
                    self.metadata.dimensions_xyz[0],
                    self.metadata.dimensions_xyz[1]
                ),
            });
        }
        Ok(decoded)
    }

    pub fn read_band_f32(
        &self,
        t: u32,
        c: u32,
        z: u32,
        y_start: u32,
        y_end: u32,
    ) -> Result<Vec<f32>, PackagingError> {
        let [width, height, _] = self.metadata.dimensions_xyz;
        if y_start > y_end || y_end > height {
            return Err(PackagingError::Tiff {
                path: self.files[0].clone(),
                message: format!("invalid y band {y_start}..{y_end} for height {height}"),
            });
        }
        let pref = self.plane_ref(t, c, z)?;
        if y_start == y_end {
            return Ok(Vec::new());
        }
        if y_start == 0 && y_end == height {
            return self.read_plane_f32(t, c, z);
        }
        let target_ifd = pref.ifd_idx;
        self.with_decoder(pref, |dec, p| {
            read_band_from_decoder(dec, p, width, height, target_ifd, y_start, y_end)
        })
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

fn count_ifds(dec: &mut Decoder<BufReader<File>>, path: &Path) -> Result<usize, PackagingError> {
    let mut n = 1usize;
    while dec.more_images() {
        dec.next_image().map_err(|e| PackagingError::Tiff {
            path: path.to_path_buf(),
            message: format!("corrupt TIFF IFD chain after page {n}: {e}"),
        })?;
        n += 1;
    }
    dec.seek_to_image(0).map_err(|e| PackagingError::Tiff {
        path: path.to_path_buf(),
        message: format!("failed seeking back to first TIFF page: {e}"),
    })?;
    Ok(n)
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
        tiff::ColorType::Gray(16) => Ok(match sample_fmt {
            2 => TiffSampleType::I16,
            3 => TiffSampleType::F16,
            _ => TiffSampleType::U16,
        }),
        tiff::ColorType::Gray(32) if sample_fmt == 3 => Ok(TiffSampleType::F32),
        other => Err(PackagingError::Tiff {
            path: path.to_path_buf(),
            message: format!("unsupported TIFF color type {other:?} (sample format {sample_fmt})"),
        }),
    }
}

pub(crate) fn decode_result_to_f32(
    res: DecodingResult,
    path: &Path,
) -> Result<Vec<f32>, PackagingError> {
    match res {
        DecodingResult::U8(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::I8(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::U16(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::I16(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::F16(v) => Ok(v.into_iter().map(f32::from).collect()),
        DecodingResult::F32(v) => Ok(v),
        _ => Err(PackagingError::Tiff {
            path: path.to_path_buf(),
            message: "unsupported decoded TIFF sample type".into(),
        }),
    }
}

fn read_tiff_resolution(dec: &mut Decoder<BufReader<File>>, tag: Tag) -> Option<TiffResolution> {
    let val = dec.get_tag(tag).ok()?;
    let px_per_unit = match val {
        tiff::decoder::ifd::Value::Rational(num, den) if den > 0 => f64::from(num) / f64::from(den),
        _ => return None,
    };
    if px_per_unit <= 0.0 || !px_per_unit.is_finite() {
        return None;
    }
    let unit = dec.get_tag_u32(Tag::ResolutionUnit).unwrap_or(1);
    let (value, unit_is_um) = match unit {
        2 => (25_400.0 / px_per_unit, true),
        3 => (10_000.0 / px_per_unit, true),
        _ => (1.0 / px_per_unit, false),
    };
    value
        .is_finite()
        .then_some(TiffResolution { value, unit_is_um })
}
