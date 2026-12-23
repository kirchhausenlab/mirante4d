use crate::error::PackagingError;
use m4d_format::os::read_exact_at;
use m4d_format::{IntensityType, PhysicalUnit};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_CACHED_MRC_FDS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MrcMode {
    Int8,
    Int16,
    Float32,
    Uint16,
    Float16,
}

impl MrcMode {
    pub fn from_raw(mode: i32) -> Option<Self> {
        match mode {
            0 => Some(Self::Int8),
            1 => Some(Self::Int16),
            2 => Some(Self::Float32),
            6 => Some(Self::Uint16),
            12 => Some(Self::Float16),
            _ => None,
        }
    }

    pub fn bytes_per_voxel(self) -> usize {
        match self {
            Self::Int8 => 1,
            Self::Int16 | Self::Uint16 | Self::Float16 => 2,
            Self::Float32 => 4,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Int8 => "i8",
            Self::Int16 => "i16",
            Self::Float32 => "f32",
            Self::Uint16 => "u16",
            Self::Float16 => "f16",
        }
    }

    pub fn recommended_intensity(self) -> IntensityType {
        match self {
            Self::Int8 => IntensityType::U8,
            Self::Int16 | Self::Uint16 | Self::Float16 | Self::Float32 => IntensityType::U16,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MrcHeader {
    pub nx: u32,
    pub ny: u32,
    pub nz: u32,
    pub nt: u32,
    pub mode: MrcMode,
    pub nsymbt: u32,
    pub big_endian: bool,
    pub voxel_spacing_micrometers: Option<[f64; 3]>,
}

pub fn parse_mrc_header(path: &Path) -> Result<MrcHeader, PackagingError> {
    let file = File::open(path).map_err(|e| PackagingError::io(path, e))?;
    let mut buf = [0u8; 1024];
    read_exact_at(&file, &mut buf, 0).map_err(|e| PackagingError::io(path, e))?;

    let big_endian = detect_big_endian(&buf);
    let read_i32 = |off: usize| -> i32 {
        let arr = [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]];
        if big_endian {
            i32::from_be_bytes(arr)
        } else {
            i32::from_le_bytes(arr)
        }
    };
    let read_f32 = |off: usize| -> f32 {
        let arr = [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]];
        if big_endian {
            f32::from_be_bytes(arr)
        } else {
            f32::from_le_bytes(arr)
        }
    };

    let nx = read_i32(0);
    let ny = read_i32(4);
    let nz_total = read_i32(8);
    let mode_raw = read_i32(12);
    let mx = read_i32(28);
    let my = read_i32(32);
    let mz = read_i32(36);
    let cella_x = read_f32(40);
    let cella_y = read_f32(44);
    let cella_z = read_f32(48);
    let ispg = read_i32(88);
    let nsymbt = read_i32(92);

    if nx <= 0 || ny <= 0 || nz_total <= 0 || nsymbt < 0 {
        return Err(PackagingError::Mrc {
            path: path.to_path_buf(),
            message: format!("invalid MRC dimensions ({nx}, {ny}, {nz_total})"),
        });
    }
    let mode = MrcMode::from_raw(mode_raw).ok_or_else(|| PackagingError::Mrc {
        path: path.to_path_buf(),
        message: format!("unsupported MRC mode {mode_raw}"),
    })?;

    let (nz, nt) = if ispg == 401 && mz > 0 && nz_total % mz == 0 {
        (mz as u32, (nz_total / mz) as u32)
    } else {
        (nz_total as u32, 1u32)
    };

    let voxel_spacing_micrometers = if mx > 0
        && my > 0
        && mz > 0
        && cella_x.is_finite()
        && cella_y.is_finite()
        && cella_z.is_finite()
        && cella_x > 0.0
        && cella_y > 0.0
        && cella_z > 0.0
    {
        Some([
            (f64::from(cella_x) / f64::from(mx)) * 1e-4,
            (f64::from(cella_y) / f64::from(my)) * 1e-4,
            (f64::from(cella_z) / f64::from(mz)) * 1e-4,
        ])
    } else {
        None
    };

    let data_offset = 1024u64
        .checked_add(nsymbt as u64)
        .ok_or_else(|| PackagingError::Mrc {
            path: path.to_path_buf(),
            message: "MRC header offset overflow".into(),
        })?;
    let expected_bytes = u64::from(nx as u32)
        .checked_mul(u64::from(ny as u32))
        .and_then(|v| v.checked_mul(u64::from(nz)))
        .and_then(|v| v.checked_mul(u64::from(nt)))
        .and_then(|v| v.checked_mul(mode.bytes_per_voxel() as u64))
        .ok_or_else(|| PackagingError::Mrc {
            path: path.to_path_buf(),
            message: "MRC payload size overflow".into(),
        })?;
    let expected_end =
        data_offset
            .checked_add(expected_bytes)
            .ok_or_else(|| PackagingError::Mrc {
                path: path.to_path_buf(),
                message: "MRC total byte length overflow".into(),
            })?;
    let file_len = file
        .metadata()
        .map_err(|e| PackagingError::io(path, e))?
        .len();
    if file_len < expected_end {
        return Err(PackagingError::Mrc {
            path: path.to_path_buf(),
            message: format!("file truncated: len {file_len} < expected {expected_end}"),
        });
    }

    Ok(MrcHeader {
        nx: nx as u32,
        ny: ny as u32,
        nz,
        nt,
        mode,
        nsymbt: nsymbt as u32,
        big_endian,
        voxel_spacing_micrometers,
    })
}

fn detect_big_endian(buf: &[u8; 1024]) -> bool {
    let machst = buf[212];
    if machst == 0x11 {
        return true;
    }
    if machst == 0x44 || machst == 0x41 {
        return false;
    }
    let le_mode = i32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
    let be_mode = i32::from_be_bytes([buf[12], buf[13], buf[14], buf[15]]);
    MrcMode::from_raw(le_mode).is_none() && MrcMode::from_raw(be_mode).is_some()
}

struct MrcFdCache {
    files: HashMap<usize, Arc<File>>,
    order: VecDeque<usize>,
}

impl MrcFdCache {
    fn new() -> Self {
        Self {
            files: HashMap::new(),
            order: VecDeque::new(),
        }
    }
}

pub struct MrcSource {
    files: Vec<(PathBuf, MrcHeader)>,
    fd_cache: Mutex<MrcFdCache>,
    dimensions_xyz: [u32; 3],
    timepoint_count: u32,
    timepoint_map: Vec<(usize, u32)>,
}

impl MrcSource {
    pub fn open(paths: Vec<PathBuf>) -> Result<Self, PackagingError> {
        if paths.is_empty() {
            return Err(PackagingError::UnsupportedSource("no MRC files".into()));
        }
        let mut files = Vec::with_capacity(paths.len());
        let first_hdr = parse_mrc_header(&paths[0])?;
        for path in paths {
            let hdr = parse_mrc_header(&path)?;
            if hdr.nx != first_hdr.nx
                || hdr.ny != first_hdr.ny
                || hdr.nz != first_hdr.nz
                || hdr.mode != first_hdr.mode
            {
                return Err(PackagingError::Mrc {
                    path,
                    message: "MRC sequence dimensions or mode mismatch".into(),
                });
            }
            files.push((path, hdr));
        }
        let mut timepoint_map = Vec::new();
        for (file_idx, (_, hdr)) in files.iter().enumerate() {
            for local_t in 0..hdr.nt {
                timepoint_map.push((file_idx, local_t));
            }
        }
        let timepoint_count =
            u32::try_from(timepoint_map.len()).map_err(|_| PackagingError::Mrc {
                path: files[0].0.clone(),
                message: "MRC total timepoint count overflow".into(),
            })?;
        Ok(Self {
            dimensions_xyz: [first_hdr.nx, first_hdr.ny, first_hdr.nz],
            timepoint_count,
            timepoint_map,
            files,
            fd_cache: Mutex::new(MrcFdCache::new()),
        })
    }

    pub fn dimensions_xyz(&self) -> [u32; 3] {
        self.dimensions_xyz
    }

    pub fn timepoint_count(&self) -> u32 {
        self.timepoint_count
    }

    pub fn mode(&self) -> MrcMode {
        self.files[0].1.mode
    }

    pub fn voxel_spacing_micrometers(&self) -> Option<[f64; 3]> {
        self.files[0].1.voxel_spacing_micrometers
    }

    pub fn preferred_unit(&self) -> Option<PhysicalUnit> {
        self.voxel_spacing_micrometers().map(|sp| {
            let min_sp = sp[0].min(sp[1]).min(sp[2]);
            if min_sp < 0.01 {
                PhysicalUnit::Nanometer
            } else {
                PhysicalUnit::Micrometer
            }
        })
    }

    fn open_file(&self, file_idx: usize) -> Result<Arc<File>, PackagingError> {
        {
            let cache = self.fd_cache.lock().expect("mrc fd cache");
            if let Some(existing) = cache.files.get(&file_idx).cloned() {
                return Ok(existing);
            }
        }
        let path = &self.files[file_idx].0;
        let opened = Arc::new(File::open(path).map_err(|e| PackagingError::io(path, e))?);
        let mut cache = self.fd_cache.lock().expect("mrc fd cache");
        if let Some(existing) = cache.files.get(&file_idx).cloned() {
            return Ok(existing);
        }
        while cache.order.len() >= MAX_CACHED_MRC_FDS {
            if let Some(evict) = cache.order.pop_front() {
                cache.files.remove(&evict);
            }
        }
        cache.order.push_back(file_idx);
        cache.files.insert(file_idx, Arc::clone(&opened));
        Ok(opened)
    }

    pub fn read_band_f32(
        &self,
        t: u32,
        z: u32,
        y_start: u32,
        y_end: u32,
    ) -> Result<Vec<f32>, PackagingError> {
        if t >= self.timepoint_count
            || z >= self.dimensions_xyz[2]
            || y_start > y_end
            || y_end > self.dimensions_xyz[1]
        {
            return Err(PackagingError::Mrc {
                path: self.files[0].0.clone(),
                message: format!(
                    "MRC read out of bounds (t={t}, z={z}, y={y_start}..{y_end}, dims={:?}, T={})",
                    self.dimensions_xyz, self.timepoint_count
                ),
            });
        }
        let (file_idx, local_t) = self.timepoint_map[t as usize];
        let (path, hdr) = &self.files[file_idx];
        let file = self.open_file(file_idx)?;
        let z_global = u64::from(local_t) * u64::from(hdr.nz) + u64::from(z);
        let rows = y_end.saturating_sub(y_start);
        let nx = u64::from(hdr.nx);
        let ny = u64::from(hdr.ny);
        let bpp = hdr.mode.bytes_per_voxel() as u64;
        let data_offset = 1024u64 + u64::from(hdr.nsymbt);
        let byte_offset = data_offset + (z_global * ny + u64::from(y_start)) * nx * bpp;
        let count = (rows as usize) * (hdr.nx as usize);
        let mut raw = vec![0u8; count * (bpp as usize)];
        read_exact_at(&file, &mut raw, byte_offset).map_err(|e| PackagingError::io(path, e))?;

        let mut out = Vec::with_capacity(count);
        match hdr.mode {
            MrcMode::Int8 => {
                for &b in &raw {
                    out.push(f32::from(b as i8));
                }
            }
            MrcMode::Int16 => {
                for &chunk in raw.as_chunks::<2>().0 {
                    let v = if hdr.big_endian {
                        i16::from_be_bytes(chunk)
                    } else {
                        i16::from_le_bytes(chunk)
                    };
                    out.push(f32::from(v));
                }
            }
            MrcMode::Uint16 => {
                for &chunk in raw.as_chunks::<2>().0 {
                    let v = if hdr.big_endian {
                        u16::from_be_bytes(chunk)
                    } else {
                        u16::from_le_bytes(chunk)
                    };
                    out.push(f32::from(v));
                }
            }
            MrcMode::Float16 => {
                for &chunk in raw.as_chunks::<2>().0 {
                    let bits = if hdr.big_endian {
                        u16::from_be_bytes(chunk)
                    } else {
                        u16::from_le_bytes(chunk)
                    };
                    out.push(f16_bits_to_f32(bits));
                }
            }
            MrcMode::Float32 => {
                for &chunk in raw.as_chunks::<4>().0 {
                    let v = if hdr.big_endian {
                        f32::from_be_bytes(chunk)
                    } else {
                        f32::from_le_bytes(chunk)
                    };
                    out.push(v);
                }
            }
        }
        Ok(out)
    }
}

pub fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1F);
    let frac = u32::from(bits & 0x03FF);
    let out_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            let mut m = frac;
            let mut e = 127 - 14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            sign | (e << 23) | (m << 13)
        }
    } else if exp == 31 {
        sign | (0xFF << 23) | (frac << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (frac << 13)
    };
    f32::from_bits(out_bits)
}
