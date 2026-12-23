use crate::codec::{decode_boundary_brick_bytes, decode_brick_bytes};
use crate::error::FormatError;
use crate::geometry::BrickKey;
use crate::index::{BrickRecord, IndexReader, read_histograms_file};
use crate::manifest::{BRICK_MASK_BYTES, IntensityType, Manifest};
use crate::os::read_exact_at;
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const MAX_CACHED_SHARD_FDS: usize = 64;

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
    files: HashMap<u32, (Arc<File>, u64)>,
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
        if index.shard_count() != manifest.shard_count {
            return Err(FormatError::InvalidIndex(format!(
                "index shard_count {} != manifest shard_count {}",
                index.shard_count(),
                manifest.shard_count
            )));
        }
        let expected_sections = usize::try_from(manifest.timepoint_count)
            .ok()
            .and_then(|t| t.checked_mul(manifest.channels.len()))
            .and_then(|tc| tc.checked_mul(manifest.levels.len()))
            .ok_or_else(|| FormatError::InvalidIndex("expected section count overflow".into()))?;
        if index.section_count() != expected_sections {
            return Err(FormatError::InvalidIndex(format!(
                "index section count {} != expected {expected_sections}",
                index.section_count()
            )));
        }
        for t in 0..manifest.timepoint_count {
            for c in 0..manifest.channels.len() as u32 {
                for (lod_idx, level) in manifest.levels.iter().enumerate() {
                    let lod = lod_idx as u32;
                    let sec = index.section(t, c, lod).ok_or_else(|| {
                        FormatError::InvalidIndex(format!("missing index section ({t},{c},{lod})"))
                    })?;
                    let grid = level.brick_grid_xyz();
                    if [sec.gx, sec.gy, sec.gz] != grid {
                        return Err(FormatError::InvalidIndex(format!(
                            "index section ({t},{c},{lod}) grid [{},{},{}] != manifest grid {grid:?}",
                            sec.gx, sec.gy, sec.gz
                        )));
                    }
                }
            }
        }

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
        let encoded = self.read_encoded_brick_payload(record)?;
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
        let encoded = self.read_encoded_brick_payload(record)?;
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

    fn read_encoded_brick_payload(&self, record: BrickRecord) -> Result<Vec<u8>, FormatError> {
        if !record.is_valid_kind() {
            return Err(FormatError::InvalidIndex(format!(
                "invalid brick kind {}",
                record.kind_bits()
            )));
        }
        if record.shard_id >= self.manifest.shard_count {
            return Err(FormatError::InvalidIndex(format!(
                "brick shard_id {} >= shard_count {}",
                record.shard_id, self.manifest.shard_count
            )));
        }
        let len = record.payload_len();
        let max_len =
            max_encoded_brick_bytes(self.manifest.intensity_type, record.is_masked_boundary());
        if len == 0 || len > max_len {
            return Err(FormatError::Codec(format!(
                "brick payload length {len} outside allowed range 1..={max_len}"
            )));
        }
        let (file, shard_len) = self.shard_file(record.shard_id)?;
        let end = record.offset.checked_add(u64::from(len));
        if end.is_none_or(|e| e > shard_len) {
            return Err(FormatError::InvalidIndex(format!(
                "brick payload offset {} len {len} exceeds shard {} size {shard_len}",
                record.offset, record.shard_id
            )));
        }
        let mut encoded = vec![0u8; len as usize];
        read_exact_at(&file, &mut encoded, record.offset)
            .map_err(|e| FormatError::io(self.shard_path(record.shard_id), e))?;
        Ok(encoded)
    }

    fn shard_path(&self, shard_id: u32) -> PathBuf {
        self.root.join("shards").join(format!("s{shard_id:06}.bin"))
    }

    fn shard_file(&self, shard_id: u32) -> Result<(Arc<File>, u64), FormatError> {
        {
            let cache = self.fd_cache.lock().expect("fd cache");
            if let Some(existing) = cache.files.get(&shard_id).cloned() {
                return Ok(existing);
            }
        }
        let path = self.shard_path(shard_id);
        let file = File::open(&path).map_err(|e| FormatError::io(&path, e))?;
        let shard_len = file
            .metadata()
            .map_err(|e| FormatError::io(&path, e))?
            .len();
        let opened = (Arc::new(file), shard_len);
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
        cache
            .files
            .insert(shard_id, (Arc::clone(&opened.0), opened.1));
        Ok(opened)
    }
}

fn max_encoded_brick_bytes(intensity_type: IntensityType, is_boundary: bool) -> u32 {
    (intensity_type.payload_bytes() + if is_boundary { BRICK_MASK_BYTES } else { 0 } + 64 * 1024)
        as u32
}

pub(crate) fn decode_to_brick_data(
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
