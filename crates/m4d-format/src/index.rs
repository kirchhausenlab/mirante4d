use crate::error::FormatError;
use crate::geometry::BrickKey;
use crate::manifest::IntensityType;
use crate::os::{read_exact_at, write_file_atomic};
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const INDEX_MAGIC: [u8; 8] = *b"M4DIDX01";
pub const HIST_MAGIC: [u8; 8] = *b"M4DHIS01";
pub const HEADER_BYTES: usize = 36;
pub const SECTION_ENTRY_BYTES: usize = 44;
pub const BRICK_RECORD_BYTES: usize = 20;
pub const BRICK_KIND_SHIFT: u32 = 30;
pub const BRICK_LEN_MASK: u32 = 0x3FFF_FFFF;
pub const BRICK_KIND_NORMAL: u32 = 0;
pub const BRICK_KIND_VOID: u32 = 1;
pub const BRICK_KIND_BOUNDARY: u32 = 2;
const EAGER_INDEX_THRESHOLD_BYTES: u64 = 64 * 1024 * 1024;
const BLOCK_CACHE_RECORDS: u64 = 3276;
const BLOCK_CACHE_MAX_BLOCKS: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LevelSection {
    pub t: u32,
    pub c: u32,
    pub lod: u32,
    pub gx: u32,
    pub gy: u32,
    pub gz: u32,
    pub file_offset: u64,
    pub brick_count: u64,
    pub section_crc32c: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrickRecord {
    pub shard_id: u32,
    pub offset: u64,
    pub compressed_len: u32,
    pub min_val: u16,
    pub max_val: u16,
}

impl BrickRecord {
    pub fn constant(value: u16) -> Self {
        Self {
            shard_id: 0,
            offset: 0,
            compressed_len: 0,
            min_val: value,
            max_val: value,
        }
    }

    pub fn void() -> Self {
        Self {
            shard_id: 0,
            offset: 0,
            compressed_len: BRICK_KIND_VOID << BRICK_KIND_SHIFT,
            min_val: 0,
            max_val: 0,
        }
    }

    pub fn with_boundary_len(
        shard_id: u32,
        offset: u64,
        payload_len: u32,
        min_val: u16,
        max_val: u16,
    ) -> Self {
        assert!(payload_len <= BRICK_LEN_MASK);
        Self {
            shard_id,
            offset,
            compressed_len: (BRICK_KIND_BOUNDARY << BRICK_KIND_SHIFT) | payload_len,
            min_val,
            max_val,
        }
    }

    pub fn kind_bits(self) -> u32 {
        self.compressed_len >> BRICK_KIND_SHIFT
    }

    pub fn payload_len(self) -> u32 {
        self.compressed_len & BRICK_LEN_MASK
    }

    pub fn is_void(self) -> bool {
        self.kind_bits() == BRICK_KIND_VOID
    }

    pub fn is_constant(self) -> bool {
        self.kind_bits() == BRICK_KIND_NORMAL && self.payload_len() == 0
    }

    pub fn is_masked_boundary(self) -> bool {
        self.kind_bits() == BRICK_KIND_BOUNDARY
    }

    pub fn is_valid_kind(self) -> bool {
        self.kind_bits() <= BRICK_KIND_BOUNDARY
    }

    pub fn needs_atlas_slot(self) -> bool {
        self.is_valid_kind() && !self.is_void() && !self.is_constant() && self.payload_len() > 0
    }

    pub fn to_bytes(self) -> [u8; BRICK_RECORD_BYTES] {
        let mut out = [0u8; BRICK_RECORD_BYTES];
        out[0..4].copy_from_slice(&self.shard_id.to_le_bytes());
        out[4..12].copy_from_slice(&self.offset.to_le_bytes());
        out[12..16].copy_from_slice(&self.compressed_len.to_le_bytes());
        out[16..18].copy_from_slice(&self.min_val.to_le_bytes());
        out[18..20].copy_from_slice(&self.max_val.to_le_bytes());
        out
    }

    pub fn from_bytes(raw: &[u8]) -> Self {
        Self {
            shard_id: u32::from_le_bytes(raw[0..4].try_into().expect("shard_id")),
            offset: u64::from_le_bytes(raw[4..12].try_into().expect("offset")),
            compressed_len: u32::from_le_bytes(raw[12..16].try_into().expect("compressed_len")),
            min_val: u16::from_le_bytes(raw[16..18].try_into().expect("min_val")),
            max_val: u16::from_le_bytes(raw[18..20].try_into().expect("max_val")),
        }
    }
}

pub struct SectionBuildData {
    pub t: u32,
    pub c: u32,
    pub lod: u32,
    pub grid_xyz: [u32; 3],
    pub records: Vec<BrickRecord>,
}

pub fn write_index_file(
    path: &Path,
    shard_count: u32,
    brick_core_dim: u16,
    brick_halo: u16,
    mut sections: Vec<SectionBuildData>,
) -> Result<(), FormatError> {
    sections.sort_by(|a, b| {
        b.lod
            .cmp(&a.lod)
            .then_with(|| a.t.cmp(&b.t))
            .then_with(|| a.c.cmp(&b.c))
    });

    let section_count = sections.len() as u64;
    let dir_bytes = sections.len() * SECTION_ENTRY_BYTES;
    let body_start = (HEADER_BYTES + dir_bytes + 4) as u64;

    let mut total_bytes = body_start as usize;
    for s in &sections {
        total_bytes += s.records.len() * BRICK_RECORD_BYTES;
    }

    let mut out = Vec::with_capacity(total_bytes);
    let mut header_body = [0u8; 32];
    header_body[0..8].copy_from_slice(&INDEX_MAGIC);
    header_body[8..16].copy_from_slice(&section_count.to_le_bytes());
    header_body[16..20].copy_from_slice(&shard_count.to_le_bytes());
    header_body[20..22].copy_from_slice(&brick_core_dim.to_le_bytes());
    header_body[22..24].copy_from_slice(&brick_halo.to_le_bytes());
    let header_crc = crc32c::crc32c(&header_body);
    out.extend_from_slice(&header_body);
    out.extend_from_slice(&header_crc.to_le_bytes());

    let mut dir_buf = Vec::with_capacity(dir_bytes);
    let mut body_buf = Vec::with_capacity(total_bytes - body_start as usize);
    let mut cursor = body_start;

    for s in &sections {
        let expected =
            u64::from(s.grid_xyz[0]) * u64::from(s.grid_xyz[1]) * u64::from(s.grid_xyz[2]);
        if s.records.len() as u64 != expected {
            return Err(FormatError::InvalidIndex(format!(
                "section ({},{},{}) record count {} != grid product {expected}",
                s.t,
                s.c,
                s.lod,
                s.records.len()
            )));
        }
        let section_start = body_buf.len();
        for rec in &s.records {
            body_buf.extend_from_slice(&rec.to_bytes());
        }
        let section_crc = crc32c::crc32c(&body_buf[section_start..]);
        let byte_len = (s.records.len() * BRICK_RECORD_BYTES) as u64;

        dir_buf.extend_from_slice(&s.t.to_le_bytes());
        dir_buf.extend_from_slice(&s.c.to_le_bytes());
        dir_buf.extend_from_slice(&s.lod.to_le_bytes());
        dir_buf.extend_from_slice(&s.grid_xyz[0].to_le_bytes());
        dir_buf.extend_from_slice(&s.grid_xyz[1].to_le_bytes());
        dir_buf.extend_from_slice(&s.grid_xyz[2].to_le_bytes());
        dir_buf.extend_from_slice(&cursor.to_le_bytes());
        dir_buf.extend_from_slice(&expected.to_le_bytes());
        dir_buf.extend_from_slice(&section_crc.to_le_bytes());
        cursor += byte_len;
    }

    let dir_crc = crc32c::crc32c(&dir_buf);
    out.extend_from_slice(&dir_buf);
    out.extend_from_slice(&dir_crc.to_le_bytes());
    out.extend_from_slice(&body_buf);

    write_file_atomic(path, &out, true).map_err(|e| FormatError::io(path, e))
}

struct BlockCache {
    blocks: HashMap<(u32, u32, u32, u64), Vec<u8>>,
    order: VecDeque<(u32, u32, u32, u64)>,
    non_constant_counts: HashMap<(u32, u32, u32), usize>,
}

impl BlockCache {
    fn new() -> Self {
        Self {
            blocks: HashMap::new(),
            order: VecDeque::new(),
            non_constant_counts: HashMap::new(),
        }
    }
}

pub struct IndexReader {
    path: PathBuf,
    file: File,
    shard_count: u32,
    sections: HashMap<(u32, u32, u32), LevelSection>,
    eager_body: Option<(u64, Vec<u8>)>,
    block_cache: Mutex<BlockCache>,
}

fn validate_brick_record(
    rec: BrickRecord,
    shard_count: u32,
    sec: LevelSection,
) -> Result<(), FormatError> {
    if !rec.is_valid_kind() {
        return Err(FormatError::InvalidIndex(format!(
            "invalid brick kind {} in section ({},{},{})",
            rec.kind_bits(),
            sec.t,
            sec.c,
            sec.lod
        )));
    }
    if rec.is_masked_boundary() && rec.payload_len() == 0 {
        return Err(FormatError::InvalidIndex(format!(
            "zero-length boundary brick in section ({},{},{})",
            sec.t, sec.c, sec.lod
        )));
    }
    if rec.needs_atlas_slot() && rec.shard_id >= shard_count {
        return Err(FormatError::InvalidIndex(format!(
            "brick shard_id {} >= shard_count {} in section ({},{},{})",
            rec.shard_id, shard_count, sec.t, sec.c, sec.lod
        )));
    }
    Ok(())
}

impl IndexReader {
    pub fn open(path: &Path) -> Result<Self, FormatError> {
        let file = File::open(path).map_err(|e| FormatError::io(path, e))?;
        let file_len = file.metadata().map_err(|e| FormatError::io(path, e))?.len();
        if file_len < HEADER_BYTES as u64 + 4 {
            return Err(FormatError::InvalidIndex("index.bin truncated".to_string()));
        }
        let mut header = [0u8; HEADER_BYTES];
        read_exact_at(&file, &mut header, 0).map_err(|e| FormatError::io(path, e))?;
        if header[0..8] != INDEX_MAGIC {
            return Err(FormatError::InvalidIndex("bad index.bin magic".to_string()));
        }
        let stored_hcrc = u32::from_le_bytes(header[32..36].try_into().expect("hcrc"));
        if crc32c::crc32c(&header[0..32]) != stored_hcrc {
            return Err(FormatError::ChecksumMismatch(
                "index.bin header".to_string(),
            ));
        }
        let section_count = u64::from_le_bytes(header[8..16].try_into().expect("section_count"));
        let shard_count = u32::from_le_bytes(header[16..20].try_into().expect("shard_count"));
        let brick_core_dim = u16::from_le_bytes(header[20..22].try_into().expect("brick_core_dim"));
        let brick_halo = u16::from_le_bytes(header[22..24].try_into().expect("brick_halo"));
        if u32::from(brick_core_dim) != crate::manifest::BRICK_CORE_DIM
            || u32::from(brick_halo) != crate::manifest::BRICK_HALO
        {
            return Err(FormatError::InvalidIndex(format!(
                "unsupported index brick geometry core={brick_core_dim} halo={brick_halo}"
            )));
        }
        let dir_bytes = section_count
            .checked_mul(SECTION_ENTRY_BYTES as u64)
            .ok_or_else(|| FormatError::InvalidIndex("section count overflow".to_string()))?;
        let dir_with_crc_bytes = dir_bytes
            .checked_add(4)
            .ok_or_else(|| FormatError::InvalidIndex("directory size overflow".to_string()))?;
        let body_start = (HEADER_BYTES as u64)
            .checked_add(dir_with_crc_bytes)
            .ok_or_else(|| FormatError::InvalidIndex("index body offset overflow".to_string()))?;
        if file_len < body_start {
            return Err(FormatError::InvalidIndex(
                "index.bin directory truncated".to_string(),
            ));
        }
        let dir_with_crc_len = usize::try_from(dir_with_crc_bytes).map_err(|_| {
            FormatError::InvalidIndex("directory exceeds addressable size".to_string())
        })?;
        let dir_bytes_len = usize::try_from(dir_bytes).map_err(|_| {
            FormatError::InvalidIndex("directory exceeds addressable size".to_string())
        })?;
        let section_count_len = usize::try_from(section_count).map_err(|_| {
            FormatError::InvalidIndex("section count exceeds addressable size".to_string())
        })?;

        let mut dir_with_crc = vec![0u8; dir_with_crc_len];
        read_exact_at(&file, &mut dir_with_crc, HEADER_BYTES as u64)
            .map_err(|e| FormatError::io(path, e))?;
        let dir_raw = &dir_with_crc[..dir_bytes_len];
        let stored_dcrc =
            u32::from_le_bytes(dir_with_crc[dir_bytes_len..].try_into().expect("dcrc"));
        if crc32c::crc32c(dir_raw) != stored_dcrc {
            return Err(FormatError::ChecksumMismatch(
                "index.bin directory".to_string(),
            ));
        }

        let mut sections = HashMap::with_capacity(section_count_len);
        for chunk in dir_raw.as_chunks::<SECTION_ENTRY_BYTES>().0 {
            let section = LevelSection {
                t: u32::from_le_bytes(chunk[0..4].try_into().expect("t")),
                c: u32::from_le_bytes(chunk[4..8].try_into().expect("c")),
                lod: u32::from_le_bytes(chunk[8..12].try_into().expect("lod")),
                gx: u32::from_le_bytes(chunk[12..16].try_into().expect("gx")),
                gy: u32::from_le_bytes(chunk[16..20].try_into().expect("gy")),
                gz: u32::from_le_bytes(chunk[20..24].try_into().expect("gz")),
                file_offset: u64::from_le_bytes(chunk[24..32].try_into().expect("offset")),
                brick_count: u64::from_le_bytes(chunk[32..40].try_into().expect("count")),
                section_crc32c: u32::from_le_bytes(chunk[40..44].try_into().expect("crc")),
            };
            if section.gx == 0 || section.gy == 0 || section.gz == 0 {
                return Err(FormatError::InvalidIndex(format!(
                    "zero grid dimension in section ({},{},{})",
                    section.t, section.c, section.lod
                )));
            }
            let expected_bricks = u64::from(section.gx)
                .checked_mul(u64::from(section.gy))
                .and_then(|v| v.checked_mul(u64::from(section.gz)))
                .ok_or_else(|| FormatError::InvalidIndex("section grid overflow".to_string()))?;
            if expected_bricks != section.brick_count {
                return Err(FormatError::InvalidIndex(format!(
                    "section ({},{},{}) brick_count {} != grid product {expected_bricks}",
                    section.t, section.c, section.lod, section.brick_count
                )));
            }
            let section_bytes = section
                .brick_count
                .checked_mul(BRICK_RECORD_BYTES as u64)
                .ok_or_else(|| {
                    FormatError::InvalidIndex("section byte size overflow".to_string())
                })?;
            let end = section
                .file_offset
                .checked_add(section_bytes)
                .ok_or_else(|| FormatError::InvalidIndex("section offset overflow".to_string()))?;
            if section.file_offset < body_start || end > file_len {
                return Err(FormatError::InvalidIndex(
                    "section out of file bounds".to_string(),
                ));
            }
            if sections
                .insert((section.t, section.c, section.lod), section)
                .is_some()
            {
                return Err(FormatError::InvalidIndex(format!(
                    "duplicate section ({},{},{})",
                    section.t, section.c, section.lod
                )));
            }
        }

        let mut spans: Vec<(u64, u64)> = sections
            .values()
            .map(|s| {
                (
                    s.file_offset,
                    s.file_offset + s.brick_count * BRICK_RECORD_BYTES as u64,
                )
            })
            .collect();
        spans.sort_unstable();
        for pair in spans.windows(2) {
            if pair[0].1 > pair[1].0 {
                return Err(FormatError::InvalidIndex(
                    "overlapping index.bin sections".to_string(),
                ));
            }
        }

        let body_len = file_len - body_start;
        let eager_body = if body_len <= EAGER_INDEX_THRESHOLD_BYTES {
            let mut body = vec![0u8; body_len as usize];
            read_exact_at(&file, &mut body, body_start).map_err(|e| FormatError::io(path, e))?;
            for section in sections.values() {
                let start = (section.file_offset - body_start) as usize;
                let end = start + (section.brick_count as usize) * BRICK_RECORD_BYTES;
                let slice = &body[start..end];
                if crc32c::crc32c(slice) != section.section_crc32c {
                    return Err(FormatError::ChecksumMismatch(format!(
                        "index.bin section ({},{},{})",
                        section.t, section.c, section.lod
                    )));
                }
                for raw in slice.as_chunks::<BRICK_RECORD_BYTES>().0 {
                    validate_brick_record(
                        BrickRecord::from_bytes(raw.as_slice()),
                        shard_count,
                        *section,
                    )?;
                }
            }
            Some((body_start, body))
        } else {
            const LAZY_SCAN_BYTES: usize = 12_800 * BRICK_RECORD_BYTES;
            let mut scratch = vec![0u8; LAZY_SCAN_BYTES];
            for section in sections.values() {
                let mut remaining = section.brick_count * BRICK_RECORD_BYTES as u64;
                let mut pos = section.file_offset;
                let mut crc = 0u32;
                while remaining > 0 {
                    let take = remaining.min(scratch.len() as u64) as usize;
                    read_exact_at(&file, &mut scratch[..take], pos)
                        .map_err(|e| FormatError::io(path, e))?;
                    crc = crc32c::crc32c_append(crc, &scratch[..take]);
                    for raw in scratch[..take].as_chunks::<BRICK_RECORD_BYTES>().0 {
                        validate_brick_record(
                            BrickRecord::from_bytes(raw.as_slice()),
                            shard_count,
                            *section,
                        )?;
                    }
                    pos += take as u64;
                    remaining -= take as u64;
                }
                if crc != section.section_crc32c {
                    return Err(FormatError::ChecksumMismatch(format!(
                        "index.bin section ({},{},{})",
                        section.t, section.c, section.lod
                    )));
                }
            }
            None
        };

        Ok(Self {
            path: path.to_path_buf(),
            file,
            shard_count,
            sections,
            eager_body,
            block_cache: Mutex::new(BlockCache::new()),
        })
    }

    pub fn shard_count(&self) -> u32 {
        self.shard_count
    }

    pub fn section_count(&self) -> usize {
        self.sections.len()
    }

    pub fn section(&self, t: u32, c: u32, lod: u32) -> Option<LevelSection> {
        self.sections.get(&(t, c, lod)).copied()
    }

    pub fn count_non_constant_section(
        &self,
        t: u32,
        c: u32,
        lod: u32,
    ) -> Result<usize, FormatError> {
        let sec_key = (t, c, lod);
        if let Some(&cached) = self
            .block_cache
            .lock()
            .expect("block cache")
            .non_constant_counts
            .get(&sec_key)
        {
            return Ok(cached);
        }
        let section = self
            .sections
            .get(&sec_key)
            .copied()
            .ok_or_else(|| FormatError::InvalidIndex(format!("missing section {sec_key:?}")))?;
        let count = if let Some((body_start, body)) = &self.eager_body {
            let start = (section.file_offset - *body_start) as usize;
            let end = start + (section.brick_count as usize) * BRICK_RECORD_BYTES;
            body[start..end]
                .as_chunks::<BRICK_RECORD_BYTES>()
                .0
                .iter()
                .filter(|raw| BrickRecord::from_bytes(raw.as_slice()).needs_atlas_slot())
                .count()
        } else {
            let mut remaining = section.brick_count;
            let mut pos = section.file_offset;
            let mut buf = vec![0u8; (BLOCK_CACHE_RECORDS as usize) * BRICK_RECORD_BYTES];
            let mut total = 0usize;
            while remaining > 0 {
                let take_recs = remaining.min(BLOCK_CACHE_RECORDS) as usize;
                let take_bytes = take_recs * BRICK_RECORD_BYTES;
                read_exact_at(&self.file, &mut buf[..take_bytes], pos)
                    .map_err(|e| FormatError::io(&self.path, e))?;
                total += buf[..take_bytes]
                    .as_chunks::<BRICK_RECORD_BYTES>()
                    .0
                    .iter()
                    .filter(|raw| BrickRecord::from_bytes(raw.as_slice()).needs_atlas_slot())
                    .count();
                pos += take_bytes as u64;
                remaining -= take_recs as u64;
            }
            total
        };
        self.block_cache
            .lock()
            .expect("block cache")
            .non_constant_counts
            .insert(sec_key, count);
        Ok(count)
    }

    pub fn lookup(&self, key: BrickKey) -> Result<BrickRecord, FormatError> {
        let section = self
            .sections
            .get(&(key.t, key.c, key.lod))
            .copied()
            .ok_or_else(|| FormatError::InvalidKey(format!("{key:?}")))?;
        if key.bx >= section.gx || key.by >= section.gy || key.bz >= section.gz {
            return Err(FormatError::InvalidKey(format!("{key:?}")));
        }
        let idx = key.linear_index([section.gx, section.gy, section.gz]);
        if let Some((body_start, body)) = &self.eager_body {
            let off =
                ((section.file_offset - body_start) + idx * BRICK_RECORD_BYTES as u64) as usize;
            let record = BrickRecord::from_bytes(&body[off..off + BRICK_RECORD_BYTES]);
            validate_brick_record(record, self.shard_count, section)?;
            return Ok(record);
        }

        let block_id = idx / BLOCK_CACHE_RECORDS;
        let in_block = (idx % BLOCK_CACHE_RECORDS) as usize;
        let cache_key = (key.t, key.c, key.lod, block_id);

        if let Some(block) = self
            .block_cache
            .lock()
            .expect("block cache")
            .blocks
            .get(&cache_key)
        {
            let off = in_block * BRICK_RECORD_BYTES;
            let record = BrickRecord::from_bytes(&block[off..off + BRICK_RECORD_BYTES]);
            validate_brick_record(record, self.shard_count, section)?;
            return Ok(record);
        }

        let first_rec = block_id * BLOCK_CACHE_RECORDS;
        let count = (section.brick_count - first_rec).min(BLOCK_CACHE_RECORDS);
        let byte_len = (count as usize) * BRICK_RECORD_BYTES;
        let mut block = vec![0u8; byte_len];
        read_exact_at(
            &self.file,
            &mut block,
            section.file_offset + first_rec * BRICK_RECORD_BYTES as u64,
        )
        .map_err(|e| FormatError::io(&self.path, e))?;

        let off = in_block * BRICK_RECORD_BYTES;
        let record = BrickRecord::from_bytes(&block[off..off + BRICK_RECORD_BYTES]);
        validate_brick_record(record, self.shard_count, section)?;

        let mut cache = self.block_cache.lock().expect("block cache");
        if !cache.blocks.contains_key(&cache_key) {
            if cache.order.len() >= BLOCK_CACHE_MAX_BLOCKS
                && let Some(evict) = cache.order.pop_front()
            {
                cache.blocks.remove(&evict);
            }
            cache.order.push_back(cache_key);
            cache.blocks.insert(cache_key, block);
        }
        Ok(record)
    }
}

pub fn write_histograms_file(
    path: &Path,
    intensity_type: IntensityType,
    histograms: &[Vec<u64>],
) -> Result<(), FormatError> {
    let bins = intensity_type.histogram_bins();
    let mut out = Vec::with_capacity(20 + histograms.len() * bins * 8 + 4);
    out.extend_from_slice(&HIST_MAGIC);
    out.extend_from_slice(&(histograms.len() as u32).to_le_bytes());
    out.extend_from_slice(&(bins as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    for hist in histograms {
        if hist.len() != bins {
            return Err(FormatError::InvalidHistograms(format!(
                "expected {bins} bins, got {}",
                hist.len()
            )));
        }
        for &count in hist {
            out.extend_from_slice(&count.to_le_bytes());
        }
    }
    let crc = crc32c::crc32c(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    write_file_atomic(path, &out, true).map_err(|e| FormatError::io(path, e))
}

pub fn read_histograms_file(
    path: &Path,
    expected_channels: usize,
    intensity_type: IntensityType,
) -> Result<Vec<Vec<u64>>, FormatError> {
    let raw = std::fs::read(path).map_err(|e| FormatError::io(path, e))?;
    if raw.len() < 24 {
        return Err(FormatError::InvalidHistograms(
            "histograms.bin truncated".to_string(),
        ));
    }
    let split = raw.len() - 4;
    let stored_crc = u32::from_le_bytes(raw[split..].try_into().expect("crc"));
    if crc32c::crc32c(&raw[..split]) != stored_crc {
        return Err(FormatError::ChecksumMismatch("histograms.bin".to_string()));
    }
    if raw[0..8] != HIST_MAGIC {
        return Err(FormatError::InvalidHistograms(
            "bad histograms.bin magic".to_string(),
        ));
    }
    let channels = u32::from_le_bytes(raw[8..12].try_into().expect("channels")) as usize;
    let bins = u32::from_le_bytes(raw[12..16].try_into().expect("bins")) as usize;
    if channels != expected_channels || bins != intensity_type.histogram_bins() {
        return Err(FormatError::InvalidHistograms(format!(
            "histogram shape ({channels}x{bins}) does not match manifest"
        )));
    }
    let expected_len = 20 + channels * bins * 8 + 4;
    if raw.len() != expected_len {
        return Err(FormatError::InvalidHistograms(format!(
            "histograms.bin size {} != expected {expected_len}",
            raw.len()
        )));
    }
    let mut result = Vec::with_capacity(channels);
    let mut pos = 20;
    for _ in 0..channels {
        let mut hist = Vec::with_capacity(bins);
        for _ in 0..bins {
            hist.push(u64::from_le_bytes(
                raw[pos..pos + 8].try_into().expect("u64"),
            ));
            pos += 8;
        }
        result.push(hist);
    }
    Ok(result)
}
