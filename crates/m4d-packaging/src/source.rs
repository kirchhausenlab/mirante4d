use crate::error::PackagingError;
use crate::mrc_source::MrcSource;
use crate::tiff_source::TiffSource;
use m4d_format::{IntensityType, PhysicalUnit};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    Tiff,
    Mrc,
}

#[derive(Debug, Clone)]
pub struct InspectedChannel {
    pub label: String,
    pub has_explicit_label: bool,
    pub source_type: String,
    pub recommended_intensity: IntensityType,
}

#[derive(Debug, Clone)]
pub struct SourceInspection {
    pub format: SourceFormat,
    pub dimensions_xyz: [u32; 3],
    pub timepoint_count: u32,
    pub channels: Vec<InspectedChannel>,
    pub voxel_spacing_micrometers: Option<[f64; 3]>,
    pub preferred_physical_unit: Option<PhysicalUnit>,
    pub time_step_seconds: Option<f64>,
    pub recommended_intensity: IntensityType,
    pub file_count: usize,
}

pub enum SourceDataset {
    Tiff(TiffSource),
    Mrc(MrcSource),
}

impl SourceDataset {
    pub fn open(path: &Path) -> Result<(Self, SourceInspection), PackagingError> {
        Self::open_paths(&[path.to_path_buf()])
    }

    pub fn open_paths(paths: &[PathBuf]) -> Result<(Self, SourceInspection), PackagingError> {
        if paths.is_empty() {
            return Err(PackagingError::UnsupportedSource(
                "no source paths provided".into(),
            ));
        }

        let mut expanded = Vec::new();
        for path in paths {
            let meta = fs::metadata(path).map_err(|e| PackagingError::io(path, e))?;
            if meta.is_file() {
                expanded.push(path.clone());
            } else if meta.is_dir() {
                expanded.extend(collect_source_files(path)?);
            } else {
                return Err(PackagingError::UnsupportedSource(format!(
                    "path is neither file nor directory: {}",
                    path.display()
                )));
            }
        }

        if expanded.is_empty() {
            let msg = if paths.len() == 1 {
                format!("no TIFF or MRC files found in {}", paths[0].display())
            } else {
                "no TIFF or MRC files found in selected sources".to_string()
            };
            return Err(PackagingError::UnsupportedSource(msg));
        }

        expanded.sort_by(|a, b| natural_path_cmp(a, b));
        let mut seen = HashSet::with_capacity(expanded.len());
        let mut files = Vec::with_capacity(expanded.len());
        for p in expanded {
            let key = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if seen.insert(key) {
                files.push(p);
            }
        }

        let is_mrc = files.iter().all(|p| is_mrc_ext(p));
        let is_tiff = files.iter().all(|p| is_tiff_ext(p));
        if is_mrc {
            let file_count = files.len();
            let src = MrcSource::open(files)?;
            let mode = src.mode();
            let rec = mode.recommended_intensity();
            let inspection = SourceInspection {
                format: SourceFormat::Mrc,
                dimensions_xyz: src.dimensions_xyz(),
                timepoint_count: src.timepoint_count(),
                channels: vec![InspectedChannel {
                    label: "Channel 1".to_string(),
                    has_explicit_label: false,
                    source_type: mode.label().to_string(),
                    recommended_intensity: rec,
                }],
                voxel_spacing_micrometers: src.voxel_spacing_micrometers(),
                preferred_physical_unit: src.preferred_unit(),
                time_step_seconds: None,
                recommended_intensity: rec,
                file_count,
            };
            Ok((Self::Mrc(src), inspection))
        } else if is_tiff {
            let file_count = files.len();
            let src = TiffSource::open(files)?;
            let m = src.metadata();
            let rec = m.sample_type.recommended_intensity();
            let channels = m
                .channel_labels
                .iter()
                .map(|lbl| InspectedChannel {
                    label: lbl.clone(),
                    has_explicit_label: m.has_explicit_labels,
                    source_type: m.sample_type.label().to_string(),
                    recommended_intensity: rec,
                })
                .collect();
            let inspection = SourceInspection {
                format: SourceFormat::Tiff,
                dimensions_xyz: m.dimensions_xyz,
                timepoint_count: m.timepoint_count,
                channels,
                voxel_spacing_micrometers: m.voxel_spacing_micrometers,
                preferred_physical_unit: m.preferred_unit,
                time_step_seconds: m.time_step_seconds,
                recommended_intensity: rec,
                file_count,
            };
            Ok((Self::Tiff(src), inspection))
        } else {
            Err(PackagingError::UnsupportedSource(
                "mixed or unrecognized file extensions (expected .tif/.tiff or .mrc/.rec)".into(),
            ))
        }
    }

    pub fn dimensions_xyz(&self) -> [u32; 3] {
        match self {
            Self::Tiff(s) => s.metadata().dimensions_xyz,
            Self::Mrc(s) => s.dimensions_xyz(),
        }
    }

    pub fn timepoint_count(&self) -> u32 {
        match self {
            Self::Tiff(s) => s.metadata().timepoint_count,
            Self::Mrc(s) => s.timepoint_count(),
        }
    }

    pub fn channel_count(&self) -> u32 {
        match self {
            Self::Tiff(s) => s.metadata().channel_count,
            Self::Mrc(_) => 1,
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
        match self {
            Self::Tiff(s) => s.read_band_f32(t, c, z, y_start, y_end),
            Self::Mrc(s) => s.read_band_f32(t, z, y_start, y_end),
        }
    }

    pub fn read_plane_f32(&self, t: u32, c: u32, z: u32) -> Result<Vec<f32>, PackagingError> {
        let ny = self.dimensions_xyz()[1];
        self.read_band_f32(t, c, z, 0, ny)
    }
}

pub fn inspect_source(path: &Path) -> Result<SourceInspection, PackagingError> {
    let (_, inspection) = SourceDataset::open(path)?;
    Ok(inspection)
}

pub fn inspect_sources(paths: &[PathBuf]) -> Result<SourceInspection, PackagingError> {
    let (_, inspection) = SourceDataset::open_paths(paths)?;
    Ok(inspection)
}

fn collect_source_files(dir: &Path) -> Result<Vec<PathBuf>, PackagingError> {
    let mut tiffs = Vec::new();
    let mut mrcs = Vec::new();
    for entry in fs::read_dir(dir).map_err(|e| PackagingError::io(dir, e))? {
        let entry = entry.map_err(|e| PackagingError::io(dir, e))?;
        let path = entry.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if is_tiff_ext(&path) {
            tiffs.push(path);
        } else if is_mrc_ext(&path) {
            mrcs.push(path);
        }
    }
    tiffs.sort_by(|a, b| natural_path_cmp(a, b));
    mrcs.sort_by(|a, b| natural_path_cmp(a, b));
    if !tiffs.is_empty() && mrcs.is_empty() {
        Ok(tiffs)
    } else if !mrcs.is_empty() && tiffs.is_empty() {
        Ok(mrcs)
    } else if tiffs.is_empty() && mrcs.is_empty() {
        Ok(Vec::new())
    } else {
        Err(PackagingError::UnsupportedSource(
            "directory contains both TIFF and MRC files".into(),
        ))
    }
}

fn is_tiff_ext(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "tif" | "tiff"))
}

fn is_mrc_ext(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "mrc" | "rec" | "st" | "map"
        )
    })
}

pub fn natural_path_cmp(a: &Path, b: &Path) -> std::cmp::Ordering {
    let sa = a.to_string_lossy();
    let sb = b.to_string_lossy();
    let mut ia = sa.chars().peekable();
    let mut ib = sb.chars().peekable();
    loop {
        match (ia.peek(), ib.peek()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(&ca), Some(&cb)) if ca.is_ascii_digit() && cb.is_ascii_digit() => {
                let mut na = 0u64;
                while let Some(&d) = ia.peek()
                    && d.is_ascii_digit()
                {
                    na = na
                        .saturating_mul(10)
                        .saturating_add(u64::from(d as u32 - '0' as u32));
                    ia.next();
                }
                let mut nb = 0u64;
                while let Some(&d) = ib.peek()
                    && d.is_ascii_digit()
                {
                    nb = nb
                        .saturating_mul(10)
                        .saturating_add(u64::from(d as u32 - '0' as u32));
                    ib.next();
                }
                let ord = na.cmp(&nb);
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
            (Some(_), Some(_)) => {
                let ord = ia.next().cmp(&ib.next());
                if ord != std::cmp::Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}
