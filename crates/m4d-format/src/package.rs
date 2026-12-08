use crate::codec::{
    EncodedBrickKind, EncodedBrickPayload, decode_boundary_brick_bytes, decode_brick_bytes,
    encode_brick_u8, encode_brick_u16,
};
use crate::error::FormatError;
use crate::geometry::BrickKey;
use crate::index::{
    BRICK_LEN_MASK, BrickRecord, IndexReader, SectionBuildData, read_histograms_file,
    write_histograms_file, write_index_file,
};
use crate::manifest::{BRICK_CORE_DIM, BRICK_HALO, IntensityType, Manifest};
use crate::os::{read_exact_at, sync_dir, sync_parent_dir, write_file_atomic};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_CACHED_SHARD_FDS: usize = 64;
const DEFAULT_TARGET_SHARD_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrickData {
    Void,
    Constant(u16),
    U8 {
        voxels: Vec<u8>,
        valid_mask: Option<Vec<u32>>,
    },
    U16 {
        voxels: Vec<u16>,
        valid_mask: Option<Vec<u32>>,
    },
}

impl BrickData {
    #[inline]
    pub fn is_core_voxel_valid(&self, lx: u32, ly: u32, lz: u32) -> bool {
        match self {
            Self::Void => false,
            Self::Constant(_) => true,
            Self::U8 { valid_mask, .. } | Self::U16 { valid_mask, .. } => match valid_mask {
                None => true,
                Some(mask) => {
                    let bit = ((lz.min(63) as usize) << 12)
                        | ((ly.min(63) as usize) << 6)
                        | (lx.min(63) as usize);
                    (mask[bit >> 5] & (1u32 << (bit & 31))) != 0
                }
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedBrickRaw {
    pub scalar: Vec<u8>,
    pub valid_mask: Option<Vec<u32>>,
}

struct FdCache {
    files: HashMap<u32, Arc<File>>,
    order: VecDeque<u32>,
}

impl FdCache {
    fn new() -> Self {
        Self {
            files: HashMap::new(),
            order: VecDeque::new(),
        }
    }
}

pub struct PackageReader {
    root: PathBuf,
    manifest: Manifest,
    histograms: Vec<Vec<u64>>,
    index: IndexReader,
    fd_cache: Mutex<FdCache>,
}

impl PackageReader {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, FormatError> {
        let root = root.as_ref().to_path_buf();
        let manifest_path = root.join("manifest.json");
        let manifest_bytes =
            fs::read(&manifest_path).map_err(|e| FormatError::io(&manifest_path, e))?;
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
            .map_err(|e| FormatError::InvalidManifest(e.to_string()))?;
        manifest.validate()?;

        let hist_path = root.join("histograms.bin");
        let histograms =
            read_histograms_file(&hist_path, manifest.channels.len(), manifest.intensity_type)?;

        let index_path = root.join("index.bin");
        let index = IndexReader::open(&index_path)?;

        Ok(Self {
            root,
            manifest,
            histograms,
            index,
            fd_cache: Mutex::new(FdCache::new()),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn histograms(&self) -> &[Vec<u64>] {
        &self.histograms
    }

    pub fn lookup_brick(&self, key: BrickKey) -> Result<BrickRecord, FormatError> {
        self.index.lookup(key)
    }

    pub fn count_non_constant_bricks(&self, t: u32, lod: u32, channels: &[u32]) -> usize {
        let mut total = 0usize;
        for &c in channels {
            if let Ok(n) = self.index.count_non_constant_section(t, c, lod) {
                total = total.saturating_add(n);
            }
        }
        total
    }

    pub fn count_non_constant_bricks_in_range(
        &self,
        t: u32,
        lod: u32,
        channels: &[u32],
        bmin: [u32; 3],
        bmax_excl: [u32; 3],
    ) -> usize {
        let mut total = 0usize;
        for &c in channels {
            for bz in bmin[2]..bmax_excl[2] {
                for by in bmin[1]..bmax_excl[1] {
                    for bx in bmin[0]..bmax_excl[0] {
                        let key = BrickKey {
                            t,
                            c,
                            lod,
                            bx,
                            by,
                            bz,
                        };
                        if self
                            .index
                            .lookup(key)
                            .is_ok_and(BrickRecord::needs_atlas_slot)
                        {
                            total = total.saturating_add(1);
                        }
                    }
                }
            }
        }
        total
    }

    pub fn read_brick_raw_bytes(
        &self,
        key: BrickKey,
    ) -> Result<Option<DecodedBrickRaw>, FormatError> {
        let record = self.index.lookup(key)?;
        if record.is_void() || record.is_constant() {
            return Ok(None);
        }
        let file = self.shard_file(record.shard_id)?;
        let mut encoded = vec![0u8; record.payload_len() as usize];
        read_exact_at(&file, &mut encoded, record.offset)
            .map_err(|e| FormatError::io(self.shard_path(record.shard_id), e))?;
        if record.is_masked_boundary() {
            let (scalar, mask) =
                decode_boundary_brick_bytes(&encoded, self.manifest.intensity_type)?;
            Ok(Some(DecodedBrickRaw {
                scalar,
                valid_mask: Some(mask),
            }))
        } else {
            let scalar = decode_brick_bytes(&encoded, self.manifest.intensity_type)?;
            Ok(Some(DecodedBrickRaw {
                scalar,
                valid_mask: None,
            }))
        }
    }

    pub fn read_brick(&self, key: BrickKey) -> Result<BrickData, FormatError> {
        let record = self.index.lookup(key)?;
        if record.is_void() {
            return Ok(BrickData::Void);
        }
        if record.is_constant() {
            return Ok(BrickData::Constant(record.min_val));
        }
        let file = self.shard_file(record.shard_id)?;
        let mut encoded = vec![0u8; record.payload_len() as usize];
        read_exact_at(&file, &mut encoded, record.offset)
            .map_err(|e| FormatError::io(self.shard_path(record.shard_id), e))?;
        let (decoded, valid_mask) = if record.is_masked_boundary() {
            let (s, m) = decode_boundary_brick_bytes(&encoded, self.manifest.intensity_type)?;
            (s, Some(m))
        } else {
            (
                decode_brick_bytes(&encoded, self.manifest.intensity_type)?,
                None,
            )
        };
        Ok(decode_to_brick_data(
            self.manifest.intensity_type,
            decoded,
            valid_mask,
        ))
    }

    fn shard_path(&self, shard_id: u32) -> PathBuf {
        self.root.join("shards").join(format!("s{shard_id:06}.bin"))
    }

    fn shard_file(&self, shard_id: u32) -> Result<Arc<File>, FormatError> {
        {
            let cache = self.fd_cache.lock().expect("fd cache");
            if let Some(existing) = cache.files.get(&shard_id).cloned() {
                return Ok(existing);
            }
        }
        let path = self.shard_path(shard_id);
        let opened = Arc::new(File::open(&path).map_err(|e| FormatError::io(&path, e))?);
        let mut cache = self.fd_cache.lock().expect("fd cache");
        if let Some(existing) = cache.files.get(&shard_id).cloned() {
            return Ok(existing);
        }
        while cache.order.len() >= MAX_CACHED_SHARD_FDS {
            if let Some(evict) = cache.order.pop_front() {
                cache.files.remove(&evict);
            }
        }
        cache.order.push_back(shard_id);
        cache.files.insert(shard_id, Arc::clone(&opened));
        Ok(opened)
    }
}

fn decode_to_brick_data(
    intensity_type: IntensityType,
    decoded: Vec<u8>,
    valid_mask: Option<Vec<u32>>,
) -> BrickData {
    match intensity_type {
        IntensityType::U8 => BrickData::U8 {
            voxels: decoded,
            valid_mask,
        },
        IntensityType::U16 => {
            let mut out = Vec::with_capacity(decoded.len() / 2);
            for &pair in decoded.as_chunks::<2>().0 {
                out.push(u16::from_le_bytes(pair));
            }
            BrickData::U16 {
                voxels: out,
                valid_mask,
            }
        }
    }
}

pub struct PackageWriter {
    temp_dir: PathBuf,
    destination: PathBuf,
    manifest: Manifest,
    target_shard_bytes: u64,
    current_shard_id: u32,
    current_shard_offset: u64,
    current_shard_writer: Option<BufWriter<File>>,
    sections: HashMap<(u32, u32, u32), Vec<BrickRecord>>,
    zstd_level: i32,
}

impl PackageWriter {
    pub fn create(destination: impl AsRef<Path>, manifest: Manifest) -> Result<Self, FormatError> {
        manifest.validate()?;
        let destination = destination.as_ref().to_path_buf();
        let parent = destination
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|e| FormatError::io(parent, e))?;
        let name = destination
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("package");
        let temp_dir = parent.join(format!(".{name}.tmp-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(temp_dir.join("shards")).map_err(|e| FormatError::io(&temp_dir, e))?;

        let mut sections = HashMap::new();
        for t in 0..manifest.timepoint_count {
            for c in 0..manifest.channels.len() as u32 {
                for (lod_idx, level) in manifest.levels.iter().enumerate() {
                    let count = level.brick_count() as usize;
                    sections.insert(
                        (t, c, lod_idx as u32),
                        vec![BrickRecord::constant(0); count],
                    );
                }
            }
        }

        Ok(Self {
            temp_dir,
            destination,
            manifest,
            target_shard_bytes: DEFAULT_TARGET_SHARD_BYTES,
            current_shard_id: 0,
            current_shard_offset: 0,
            current_shard_writer: None,
            sections,
            zstd_level: 1,
        })
    }

    pub fn set_target_shard_bytes(&mut self, bytes: u64) {
        self.target_shard_bytes = bytes.max(1024 * 1024);
    }

    pub fn start_new_shard(&mut self) -> Result<(), FormatError> {
        if let Some(writer) = self.current_shard_writer.as_mut() {
            writer
                .flush()
                .map_err(|e| FormatError::io(&self.temp_dir, e))?;
            writer
                .get_ref()
                .sync_all()
                .map_err(|e| FormatError::io(&self.temp_dir, e))?;
            self.current_shard_writer = None;
            self.current_shard_id += 1;
            self.current_shard_offset = 0;
        }
        Ok(())
    }

    pub fn write_encoded_brick(
        &mut self,
        key: BrickKey,
        payload: &EncodedBrickPayload,
    ) -> Result<(), FormatError> {
        let level = self
            .manifest
            .levels
            .get(key.lod as usize)
            .ok_or_else(|| FormatError::InvalidKey(format!("{key:?}")))?;
        let grid = level.brick_grid_xyz();
        if key.bx >= grid[0] || key.by >= grid[1] || key.bz >= grid[2] {
            return Err(FormatError::InvalidKey(format!("{key:?}")));
        }
        let idx = key.linear_index(grid) as usize;
        let has_slot = self
            .sections
            .get(&(key.t, key.c, key.lod))
            .is_some_and(|recs| idx < recs.len());
        if !has_slot {
            return Err(FormatError::InvalidKey(format!("{key:?}")));
        }

        let record = match payload.kind {
            EncodedBrickKind::Void => BrickRecord::void(),
            EncodedBrickKind::Constant => BrickRecord::constant(payload.min_val),
            EncodedBrickKind::AllValid | EncodedBrickKind::Boundary => {
                let bytes = payload.bytes.as_deref().ok_or_else(|| {
                    FormatError::Codec("missing bytes for non-constant brick".to_string())
                })?;
                if bytes.is_empty() {
                    return Err(FormatError::Codec(
                        "empty bytes for non-constant brick".to_string(),
                    ));
                }
                if bytes.len() > BRICK_LEN_MASK as usize {
                    return Err(FormatError::Codec(format!(
                        "encoded brick payload too large: {} bytes",
                        bytes.len()
                    )));
                }
                let (shard_id, offset) = self.append_shard_bytes(bytes)?;
                if payload.kind == EncodedBrickKind::Boundary {
                    BrickRecord::with_boundary_len(
                        shard_id,
                        offset,
                        bytes.len() as u32,
                        payload.min_val,
                        payload.max_val,
                    )
                } else {
                    BrickRecord {
                        shard_id,
                        offset,
                        compressed_len: bytes.len() as u32,
                        min_val: payload.min_val,
                        max_val: payload.max_val,
                    }
                }
            }
        };
        let recs = self
            .sections
            .get_mut(&(key.t, key.c, key.lod))
            .expect("validated section");
        recs[idx] = record;
        Ok(())
    }

    fn append_shard_bytes(&mut self, bytes: &[u8]) -> Result<(u32, u64), FormatError> {
        if self.current_shard_writer.is_some()
            && self.current_shard_offset > 0
            && self.current_shard_offset + bytes.len() as u64 > self.target_shard_bytes
        {
            self.start_new_shard()?;
        }
        if self.current_shard_writer.is_none() {
            let shard_path = self
                .temp_dir
                .join("shards")
                .join(format!("s{:06}.bin", self.current_shard_id));
            let file = File::create(&shard_path).map_err(|e| FormatError::io(&shard_path, e))?;
            self.current_shard_writer = Some(BufWriter::with_capacity(256 * 1024, file));
            self.current_shard_offset = 0;
        }
        let offset = self.current_shard_offset;
        let shard_id = self.current_shard_id;
        let writer = self.current_shard_writer.as_mut().expect("shard writer");
        if let Err(err) = writer.write_all(bytes) {
            if writer.buffer().is_empty() {
                let _ = writer.get_ref().set_len(offset);
                let synced = writer.get_ref().sync_all().is_ok();
                if offset == 0 || synced {
                    self.current_shard_writer = None;
                    self.current_shard_id += 1;
                    self.current_shard_offset = 0;
                }
            }
            return Err(FormatError::io(&self.temp_dir, err));
        }
        self.current_shard_offset += bytes.len() as u64;
        Ok((shard_id, offset))
    }

    pub fn write_brick_u8(&mut self, key: BrickKey, voxels: &[u8]) -> Result<(), FormatError> {
        let encoded = encode_brick_u8(voxels, self.zstd_level)?;
        self.write_encoded_brick(key, &encoded)
    }

    pub fn write_brick_u16(&mut self, key: BrickKey, voxels: &[u16]) -> Result<(), FormatError> {
        let encoded = encode_brick_u16(voxels, self.zstd_level)?;
        self.write_encoded_brick(key, &encoded)
    }

    pub fn temp_dir(&self) -> &Path {
        &self.temp_dir
    }

    pub fn flush_current_shard(&mut self) -> Result<(), FormatError> {
        if let Some(writer) = self.current_shard_writer.as_mut() {
            writer
                .flush()
                .map_err(|e| FormatError::io(&self.temp_dir, e))?;
        }
        Ok(())
    }

    pub fn read_written_brick(&self, key: BrickKey) -> Result<BrickData, FormatError> {
        let level = self
            .manifest
            .levels
            .get(key.lod as usize)
            .ok_or_else(|| FormatError::InvalidKey(format!("{key:?}")))?;
        let grid = level.brick_grid_xyz();
        if key.bx >= grid[0] || key.by >= grid[1] || key.bz >= grid[2] {
            return Err(FormatError::InvalidKey(format!("{key:?}")));
        }
        let idx = key.linear_index(grid) as usize;
        let recs = self
            .sections
            .get(&(key.t, key.c, key.lod))
            .ok_or_else(|| FormatError::InvalidKey(format!("{key:?}")))?;
        let record = *recs
            .get(idx)
            .ok_or_else(|| FormatError::InvalidKey(format!("{key:?}")))?;
        if record.is_void() {
            return Ok(BrickData::Void);
        }
        if record.is_constant() {
            return Ok(BrickData::Constant(record.min_val));
        }
        let shard_path = self
            .temp_dir
            .join("shards")
            .join(format!("s{:06}.bin", record.shard_id));
        let file = File::open(&shard_path).map_err(|e| FormatError::io(&shard_path, e))?;
        let mut encoded = vec![0u8; record.payload_len() as usize];
        read_exact_at(&file, &mut encoded, record.offset)
            .map_err(|e| FormatError::io(&shard_path, e))?;
        let (decoded, valid_mask) = if record.is_masked_boundary() {
            let (s, m) = decode_boundary_brick_bytes(&encoded, self.manifest.intensity_type)?;
            (s, Some(m))
        } else {
            (
                decode_brick_bytes(&encoded, self.manifest.intensity_type)?,
                None,
            )
        };
        Ok(decode_to_brick_data(
            self.manifest.intensity_type,
            decoded,
            valid_mask,
        ))
    }

    pub fn finish(
        mut self,
        histograms: &[Vec<u64>],
        overwrite: bool,
    ) -> Result<PathBuf, FormatError> {
        if !overwrite && fs::symlink_metadata(&self.destination).is_ok() {
            return Err(FormatError::io(
                &self.destination,
                std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "destination already exists",
                ),
            ));
        }
        self.start_new_shard()?;
        let shard_count = self.current_shard_id;
        self.manifest.shard_count = shard_count;

        let mut section_data = Vec::with_capacity(self.sections.len());
        for ((t, c, lod), records) in std::mem::take(&mut self.sections) {
            let grid_xyz = self.manifest.levels[lod as usize].brick_grid_xyz();
            section_data.push(SectionBuildData {
                t,
                c,
                lod,
                grid_xyz,
                records,
            });
        }

        write_index_file(
            &self.temp_dir.join("index.bin"),
            shard_count,
            BRICK_CORE_DIM as u16,
            BRICK_HALO as u16,
            section_data,
        )?;
        write_histograms_file(
            &self.temp_dir.join("histograms.bin"),
            self.manifest.intensity_type,
            histograms,
        )?;
        let manifest_json = serde_json::to_vec_pretty(&self.manifest)
            .map_err(|e| FormatError::InvalidManifest(e.to_string()))?;
        write_file_atomic(&self.temp_dir.join("manifest.json"), &manifest_json, true)
            .map_err(|e| FormatError::io(&self.temp_dir, e))?;

        let shards_dir = self.temp_dir.join("shards");
        let _ = sync_dir(&shards_dir);
        let labels_dir = self.temp_dir.join("labels");
        if labels_dir.is_dir() {
            let _ = sync_dir(&labels_dir);
        }
        let _ = sync_dir(&self.temp_dir);

        if overwrite && fs::symlink_metadata(&self.destination).is_ok() {
            let parent = self
                .destination
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            let backup = parent.join(format!(".m4d-backup-{}", uuid::Uuid::new_v4()));
            fs::rename(&self.destination, &backup)
                .map_err(|e| FormatError::io(&self.destination, e))?;
            if let Err(err) = fs::rename(&self.temp_dir, &self.destination) {
                let _ = fs::rename(&backup, &self.destination);
                return Err(FormatError::io(&self.destination, err));
            }
            let _ = sync_parent_dir(&self.destination);
            if fs::symlink_metadata(&backup).is_ok_and(|m| m.is_dir()) {
                let _ = fs::remove_dir_all(&backup);
            } else {
                let _ = fs::remove_file(&backup);
            }
            let _ = sync_parent_dir(&self.destination);
        } else {
            if !overwrite && fs::symlink_metadata(&self.destination).is_ok() {
                return Err(FormatError::io(
                    &self.destination,
                    std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "destination already exists",
                    ),
                ));
            }
            fs::rename(&self.temp_dir, &self.destination)
                .map_err(|e| FormatError::io(&self.destination, e))?;
            let _ = sync_parent_dir(&self.destination);
        }
        Ok(self.destination.clone())
    }
}

impl Drop for PackageWriter {
    fn drop(&mut self) {
        self.current_shard_writer = None;
        if self.temp_dir.exists() {
            let _ = fs::remove_dir_all(&self.temp_dir);
        }
    }
}
