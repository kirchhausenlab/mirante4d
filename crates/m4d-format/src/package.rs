use crate::codec::{decode_brick_bytes, encode_brick_u8, encode_brick_u16};
use crate::error::FormatError;
use crate::geometry::BrickKey;
use crate::index::{
    BrickRecord, IndexReader, SectionBuildData, read_histograms_file, write_histograms_file,
    write_index_file,
};
use crate::manifest::{BRICK_CORE_DIM, BRICK_HALO, IntensityType, Manifest};
use crate::os::{read_exact_at, write_file_atomic};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_CACHED_SHARD_FDS: usize = 64;
const DEFAULT_TARGET_SHARD_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrickData {
    Constant(u16),
    U8(Vec<u8>),
    U16(Vec<u16>),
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
                        if self.index.lookup(key).is_ok_and(|rec| !rec.is_constant()) {
                            total = total.saturating_add(1);
                        }
                    }
                }
            }
        }
        total
    }

    pub fn read_brick_raw_bytes(&self, key: BrickKey) -> Result<Option<Vec<u8>>, FormatError> {
        let record = self.index.lookup(key)?;
        if record.is_constant() {
            return Ok(None);
        }
        let file = self.shard_file(record.shard_id)?;
        let mut encoded = vec![0u8; record.compressed_len as usize];
        read_exact_at(&file, &mut encoded, record.offset)
            .map_err(|e| FormatError::io(self.shard_path(record.shard_id), e))?;
        let decoded = decode_brick_bytes(&encoded, self.manifest.intensity_type)?;
        Ok(Some(decoded))
    }

    pub fn read_brick(&self, key: BrickKey) -> Result<BrickData, FormatError> {
        let record = self.index.lookup(key)?;
        if record.is_constant() {
            return Ok(BrickData::Constant(record.min_val));
        }
        let file = self.shard_file(record.shard_id)?;
        let mut encoded = vec![0u8; record.compressed_len as usize];
        read_exact_at(&file, &mut encoded, record.offset)
            .map_err(|e| FormatError::io(self.shard_path(record.shard_id), e))?;
        let decoded = decode_brick_bytes(&encoded, self.manifest.intensity_type)?;
        match self.manifest.intensity_type {
            IntensityType::U8 => Ok(BrickData::U8(decoded)),
            IntensityType::U16 => {
                let mut out = Vec::with_capacity(decoded.len() / 2);
                for &pair in decoded.as_chunks::<2>().0 {
                    out.push(u16::from_le_bytes(pair));
                }
                Ok(BrickData::U16(out))
            }
        }
    }

    fn shard_path(&self, shard_id: u32) -> PathBuf {
        self.root.join("shards").join(format!("s{shard_id:06}.bin"))
    }

    fn shard_file(&self, shard_id: u32) -> Result<Arc<File>, FormatError> {
        {
            let mut cache = self.fd_cache.lock().expect("fd cache");
            if let Some(existing) = cache.files.get(&shard_id).cloned() {
                return Ok(existing);
            }
            if cache.order.len() >= MAX_CACHED_SHARD_FDS
                && let Some(evict) = cache.order.pop_front()
            {
                cache.files.remove(&evict);
            }
        }
        let path = self.shard_path(shard_id);
        let opened = Arc::new(File::open(&path).map_err(|e| FormatError::io(&path, e))?);
        let mut cache = self.fd_cache.lock().expect("fd cache");
        if let Some(existing) = cache.files.get(&shard_id).cloned() {
            return Ok(existing);
        }
        cache.order.push_back(shard_id);
        cache.files.insert(shard_id, Arc::clone(&opened));
        Ok(opened)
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
        if let Some(mut writer) = self.current_shard_writer.take() {
            writer
                .flush()
                .map_err(|e| FormatError::io(&self.temp_dir, e))?;
            self.current_shard_id += 1;
            self.current_shard_offset = 0;
        }
        Ok(())
    }

    pub fn write_precompressed_brick(
        &mut self,
        key: BrickKey,
        encoded: Option<&[u8]>,
        min_val: u16,
        max_val: u16,
    ) -> Result<(), FormatError> {
        let grid = self.manifest.levels[key.lod as usize].brick_grid_xyz();
        let idx = key.linear_index(grid) as usize;
        let record = match encoded {
            None => BrickRecord::constant(min_val),
            Some(bytes) => {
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
                    let file =
                        File::create(&shard_path).map_err(|e| FormatError::io(&shard_path, e))?;
                    self.current_shard_writer = Some(BufWriter::with_capacity(256 * 1024, file));
                    self.current_shard_offset = 0;
                }
                let offset = self.current_shard_offset;
                let writer = self.current_shard_writer.as_mut().expect("shard writer");
                writer
                    .write_all(bytes)
                    .map_err(|e| FormatError::io(&self.temp_dir, e))?;
                self.current_shard_offset += bytes.len() as u64;
                BrickRecord {
                    shard_id: self.current_shard_id,
                    offset,
                    compressed_len: bytes.len() as u32,
                    min_val,
                    max_val,
                }
            }
        };
        let recs = self
            .sections
            .get_mut(&(key.t, key.c, key.lod))
            .ok_or_else(|| FormatError::InvalidKey(format!("{key:?}")))?;
        recs[idx] = record;
        Ok(())
    }

    pub fn write_brick_u8(&mut self, key: BrickKey, voxels: &[u8]) -> Result<(), FormatError> {
        let encoded = encode_brick_u8(voxels, self.zstd_level)?;
        self.write_precompressed_brick(
            key,
            encoded.bytes.as_deref(),
            encoded.min_val,
            encoded.max_val,
        )
    }

    pub fn write_brick_u16(&mut self, key: BrickKey, voxels: &[u16]) -> Result<(), FormatError> {
        let encoded = encode_brick_u16(voxels, self.zstd_level)?;
        self.write_precompressed_brick(
            key,
            encoded.bytes.as_deref(),
            encoded.min_val,
            encoded.max_val,
        )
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
        let grid = self.manifest.levels[key.lod as usize].brick_grid_xyz();
        let idx = key.linear_index(grid) as usize;
        let recs = self
            .sections
            .get(&(key.t, key.c, key.lod))
            .ok_or_else(|| FormatError::InvalidKey(format!("{key:?}")))?;
        let record = recs[idx];
        if record.is_constant() {
            return Ok(BrickData::Constant(record.min_val));
        }
        let shard_path = self
            .temp_dir
            .join("shards")
            .join(format!("s{:06}.bin", record.shard_id));
        let file = File::open(&shard_path).map_err(|e| FormatError::io(&shard_path, e))?;
        let mut encoded = vec![0u8; record.compressed_len as usize];
        read_exact_at(&file, &mut encoded, record.offset)
            .map_err(|e| FormatError::io(&shard_path, e))?;
        let decoded = decode_brick_bytes(&encoded, self.manifest.intensity_type)?;
        match self.manifest.intensity_type {
            IntensityType::U8 => Ok(BrickData::U8(decoded)),
            IntensityType::U16 => {
                let mut out = Vec::with_capacity(decoded.len() / 2);
                for &pair in decoded.as_chunks::<2>().0 {
                    out.push(u16::from_le_bytes(pair));
                }
                Ok(BrickData::U16(out))
            }
        }
    }

    pub fn finish(
        mut self,
        histograms: &[Vec<u64>],
        overwrite: bool,
    ) -> Result<PathBuf, FormatError> {
        if let Some(mut writer) = self.current_shard_writer.take() {
            writer
                .flush()
                .map_err(|e| FormatError::io(&self.temp_dir, e))?;
            self.current_shard_id += 1;
        }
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

        if overwrite && self.destination.exists() {
            fs::remove_dir_all(&self.destination)
                .map_err(|e| FormatError::io(&self.destination, e))?;
        }
        fs::rename(&self.temp_dir, &self.destination)
            .map_err(|e| FormatError::io(&self.destination, e))?;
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
