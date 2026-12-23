use crate::codec::{
    EncodedBrickKind, EncodedBrickPayload, decode_boundary_brick_bytes, decode_brick_bytes,
    encode_brick_u8, encode_brick_u16,
};
use crate::error::FormatError;
use crate::geometry::BrickKey;
use crate::index::{
    BRICK_LEN_MASK, BrickRecord, SectionBuildData, write_histograms_file, write_index_file,
};
use crate::manifest::{BRICK_CORE_DIM, BRICK_HALO, Manifest};
use crate::os::{read_exact_at, sync_dir, sync_parent_dir, write_file_atomic};
use crate::package::{BrickData, decode_to_brick_data};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const DEFAULT_TARGET_SHARD_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CACHED_WRITER_READ_FDS: usize = 64;

struct WriterFdCache {
    files: HashMap<u32, Arc<File>>,
    order: VecDeque<u32>,
}

impl WriterFdCache {
    fn new() -> Self {
        Self {
            files: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn clear(&mut self) {
        self.files.clear();
        self.order.clear();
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
    poisoned: bool,
    read_fd_cache: Mutex<WriterFdCache>,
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
            poisoned: false,
            read_fd_cache: Mutex::new(WriterFdCache::new()),
            sections,
            zstd_level: 1,
        })
    }

    pub fn set_target_shard_bytes(&mut self, bytes: u64) {
        self.target_shard_bytes = bytes.max(1024 * 1024);
    }

    fn check_not_poisoned(&self) -> Result<(), FormatError> {
        if self.poisoned {
            return Err(FormatError::io(
                &self.temp_dir,
                std::io::Error::other("package writer poisoned after shard write error"),
            ));
        }
        Ok(())
    }

    pub fn start_new_shard(&mut self) -> Result<(), FormatError> {
        self.check_not_poisoned()?;
        if let Some(writer) = self.current_shard_writer.as_mut() {
            if let Err(err) = writer.flush() {
                if let Some(bad) = self.current_shard_writer.take() {
                    let _ = bad.into_parts();
                }
                self.poisoned = true;
                return Err(FormatError::io(&self.temp_dir, err));
            }
            if let Err(err) = writer.get_ref().sync_all() {
                if let Some(bad) = self.current_shard_writer.take() {
                    let _ = bad.into_parts();
                }
                self.poisoned = true;
                return Err(FormatError::io(&self.temp_dir, err));
            }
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
        self.check_not_poisoned()?;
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
        self.check_not_poisoned()?;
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
            if let Some(bad) = self.current_shard_writer.take() {
                let clean = bad.buffer().is_empty();
                let (file, _) = bad.into_parts();
                if clean {
                    let truncated = file.set_len(offset).is_ok();
                    let synced = file.sync_all().is_ok();
                    if truncated && synced {
                        self.current_shard_id += 1;
                        self.current_shard_offset = 0;
                    } else {
                        self.poisoned = true;
                    }
                } else {
                    self.poisoned = true;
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
        self.check_not_poisoned()?;
        if let Some(writer) = self.current_shard_writer.as_mut()
            && let Err(err) = writer.flush()
        {
            if let Some(bad) = self.current_shard_writer.take() {
                let _ = bad.into_parts();
            }
            self.poisoned = true;
            return Err(FormatError::io(&self.temp_dir, err));
        }
        Ok(())
    }

    pub fn read_written_brick(&self, key: BrickKey) -> Result<BrickData, FormatError> {
        self.check_not_poisoned()?;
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
        let file = self.open_shard_for_read(record.shard_id)?;
        let shard_path = self
            .temp_dir
            .join("shards")
            .join(format!("s{:06}.bin", record.shard_id));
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

    fn open_shard_for_read(&self, shard_id: u32) -> Result<Arc<File>, FormatError> {
        {
            let cache = self
                .read_fd_cache
                .lock()
                .map_err(|_| FormatError::InvalidIndex("writer fd cache poisoned".into()))?;
            if let Some(existing) = cache.files.get(&shard_id) {
                return Ok(Arc::clone(existing));
            }
        }
        let shard_path = self
            .temp_dir
            .join("shards")
            .join(format!("s{:06}.bin", shard_id));
        let opened =
            Arc::new(File::open(&shard_path).map_err(|e| FormatError::io(&shard_path, e))?);
        let mut cache = self
            .read_fd_cache
            .lock()
            .map_err(|_| FormatError::InvalidIndex("writer fd cache poisoned".into()))?;
        if let Some(existing) = cache.files.get(&shard_id) {
            return Ok(Arc::clone(existing));
        }
        while cache.order.len() >= MAX_CACHED_WRITER_READ_FDS {
            if let Some(evict) = cache.order.pop_front() {
                cache.files.remove(&evict);
            }
        }
        cache.order.push_back(shard_id);
        cache.files.insert(shard_id, Arc::clone(&opened));
        Ok(opened)
    }

    pub fn finish(
        mut self,
        histograms: &[Vec<u64>],
        overwrite: bool,
    ) -> Result<PathBuf, FormatError> {
        self.check_not_poisoned()?;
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
        self.read_fd_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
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
        if let Some(writer) = self.current_shard_writer.take() {
            let _ = writer.into_parts();
        }
        self.read_fd_cache
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if self.temp_dir.exists() {
            let _ = fs::remove_dir_all(&self.temp_dir);
        }
    }
}
