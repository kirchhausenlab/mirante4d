use crate::error::FormatError;
use crate::manifest::{
    BRICK_CORE_DIM, BRICK_CORE_VOXELS, BRICK_MASK_BYTES, BRICK_MASK_WORDS, BRICK_PAYLOAD_DIM,
    BRICK_PAYLOAD_VOXELS, IntensityType,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncodedBrickKind {
    Void,
    Constant,
    AllValid,
    Boundary,
}

pub struct EncodedBrickPayload {
    pub kind: EncodedBrickKind,
    pub bytes: Option<Vec<u8>>,
    pub min_val: u16,
    pub max_val: u16,
}

pub fn encode_brick_u8(voxels: &[u8], zstd_level: i32) -> Result<EncodedBrickPayload, FormatError> {
    if voxels.len() != BRICK_PAYLOAD_VOXELS {
        return Err(FormatError::Codec(format!(
            "expected {} u8 voxels, got {}",
            BRICK_PAYLOAD_VOXELS,
            voxels.len()
        )));
    }
    let mut min_v = u8::MAX;
    let mut max_v = u8::MIN;
    for &v in voxels {
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    if min_v == max_v {
        return Ok(EncodedBrickPayload {
            kind: EncodedBrickKind::Constant,
            bytes: None,
            min_val: u16::from(min_v),
            max_val: u16::from(max_v),
        });
    }
    let compressed = encode_raw_bytes(voxels, zstd_level)?;
    Ok(EncodedBrickPayload {
        kind: EncodedBrickKind::AllValid,
        bytes: Some(compressed),
        min_val: u16::from(min_v),
        max_val: u16::from(max_v),
    })
}

pub fn encode_brick_u16(
    voxels: &[u16],
    zstd_level: i32,
) -> Result<EncodedBrickPayload, FormatError> {
    if voxels.len() != BRICK_PAYLOAD_VOXELS {
        return Err(FormatError::Codec(format!(
            "expected {} u16 voxels, got {}",
            BRICK_PAYLOAD_VOXELS,
            voxels.len()
        )));
    }
    let mut min_v = u16::MAX;
    let mut max_v = u16::MIN;
    for &v in voxels {
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    if min_v == max_v {
        return Ok(EncodedBrickPayload {
            kind: EncodedBrickKind::Constant,
            bytes: None,
            min_val: min_v,
            max_val: max_v,
        });
    }
    let mut raw = Vec::with_capacity(voxels.len() * 2);
    for &v in voxels {
        raw.extend_from_slice(&v.to_le_bytes());
    }
    let compressed = encode_raw_bytes(&raw, zstd_level)?;
    Ok(EncodedBrickPayload {
        kind: EncodedBrickKind::AllValid,
        bytes: Some(compressed),
        min_val: min_v,
        max_val: max_v,
    })
}

pub fn encode_masked_brick_u8(
    voxels: &[u8],
    valid_mask: &[u32; BRICK_MASK_WORDS],
    zstd_level: i32,
) -> Result<EncodedBrickPayload, FormatError> {
    if voxels.len() != BRICK_PAYLOAD_VOXELS {
        return Err(FormatError::Codec(format!(
            "expected {} u8 voxels, got {}",
            BRICK_PAYLOAD_VOXELS,
            voxels.len()
        )));
    }
    let valid_count = count_mask_ones(valid_mask);
    if valid_count == 0 {
        return Ok(EncodedBrickPayload {
            kind: EncodedBrickKind::Void,
            bytes: None,
            min_val: 0,
            max_val: 0,
        });
    }
    if valid_count == BRICK_CORE_VOXELS {
        return encode_brick_u8(voxels, zstd_level);
    }
    let (min_val, max_val) = boundary_min_max(valid_mask, |idx| u16::from(voxels[idx]));
    let scalar_blob = encode_raw_bytes(voxels, zstd_level)?;
    let mask_blob = encode_mask_words(valid_mask, zstd_level)?;
    let packed = pack_boundary_blobs(&scalar_blob, &mask_blob);
    Ok(EncodedBrickPayload {
        kind: EncodedBrickKind::Boundary,
        bytes: Some(packed),
        min_val,
        max_val,
    })
}

pub fn encode_masked_brick_u16(
    voxels: &[u16],
    valid_mask: &[u32; BRICK_MASK_WORDS],
    zstd_level: i32,
) -> Result<EncodedBrickPayload, FormatError> {
    if voxels.len() != BRICK_PAYLOAD_VOXELS {
        return Err(FormatError::Codec(format!(
            "expected {} u16 voxels, got {}",
            BRICK_PAYLOAD_VOXELS,
            voxels.len()
        )));
    }
    let valid_count = count_mask_ones(valid_mask);
    if valid_count == 0 {
        return Ok(EncodedBrickPayload {
            kind: EncodedBrickKind::Void,
            bytes: None,
            min_val: 0,
            max_val: 0,
        });
    }
    if valid_count == BRICK_CORE_VOXELS {
        return encode_brick_u16(voxels, zstd_level);
    }
    let (min_val, max_val) = boundary_min_max(valid_mask, |idx| voxels[idx]);
    let mut raw = Vec::with_capacity(voxels.len() * 2);
    for &v in voxels {
        raw.extend_from_slice(&v.to_le_bytes());
    }
    let scalar_blob = encode_raw_bytes(&raw, zstd_level)?;
    let mask_blob = encode_mask_words(valid_mask, zstd_level)?;
    let packed = pack_boundary_blobs(&scalar_blob, &mask_blob);
    Ok(EncodedBrickPayload {
        kind: EncodedBrickKind::Boundary,
        bytes: Some(packed),
        min_val,
        max_val,
    })
}

fn count_mask_ones(mask: &[u32; BRICK_MASK_WORDS]) -> usize {
    mask.iter().map(|w| w.count_ones() as usize).sum()
}

fn boundary_min_max(
    valid_mask: &[u32; BRICK_MASK_WORDS],
    sample: impl Fn(usize) -> u16,
) -> (u16, u16) {
    let mut active = vec![false; BRICK_PAYLOAD_VOXELS];
    let dim = BRICK_CORE_DIM as usize;
    let pdim = BRICK_PAYLOAD_DIM as usize;
    for lz in 0..dim {
        for ly in 0..dim {
            let row_bit_base = (lz << 12) | (ly << 6);
            for lx in 0..dim {
                let bit = row_bit_base | lx;
                if (valid_mask[bit >> 5] & (1u32 << (bit & 31))) == 0 {
                    continue;
                }
                let pz = lz + 1;
                let py = ly + 1;
                let px = lx + 1;
                for dz in (pz - 1)..=(pz + 1) {
                    let z_off = dz * pdim * pdim;
                    for dy in (py - 1)..=(py + 1) {
                        let yz_off = z_off + dy * pdim;
                        active[yz_off + px - 1] = true;
                        active[yz_off + px] = true;
                        active[yz_off + px + 1] = true;
                    }
                }
            }
        }
    }
    let mut min_v = u16::MAX;
    let mut max_v = u16::MIN;
    for (idx, &is_active) in active.iter().enumerate() {
        if !is_active {
            continue;
        }
        let v = sample(idx);
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
    }
    if min_v > max_v {
        (0, 0)
    } else {
        (min_v, max_v)
    }
}

fn encode_mask_words(
    valid_mask: &[u32; BRICK_MASK_WORDS],
    zstd_level: i32,
) -> Result<Vec<u8>, FormatError> {
    let mut raw = Vec::with_capacity(BRICK_MASK_BYTES);
    for &w in valid_mask {
        raw.extend_from_slice(&w.to_le_bytes());
    }
    encode_raw_bytes(&raw, zstd_level)
}

fn pack_boundary_blobs(scalar_blob: &[u8], mask_blob: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + scalar_blob.len() + mask_blob.len());
    out.extend_from_slice(&(scalar_blob.len() as u32).to_le_bytes());
    out.extend_from_slice(scalar_blob);
    out.extend_from_slice(mask_blob);
    out
}

pub fn encode_raw_bytes(raw: &[u8], zstd_level: i32) -> Result<Vec<u8>, FormatError> {
    let mut compressor =
        zstd::bulk::Compressor::new(zstd_level).map_err(|e| FormatError::Codec(e.to_string()))?;
    compressor
        .include_checksum(false)
        .map_err(|e| FormatError::Codec(e.to_string()))?;
    let mut compressed = compressor
        .compress(raw)
        .map_err(|e| FormatError::Codec(e.to_string()))?;
    let crc = crc32c::crc32c(&compressed);
    compressed.extend_from_slice(&crc.to_le_bytes());
    Ok(compressed)
}

pub fn decode_raw_bytes(encoded: &[u8], expected_len: usize) -> Result<Vec<u8>, FormatError> {
    if encoded.len() < 5 {
        return Err(FormatError::Codec(
            "encoded brick shorter than checksum trailer".to_string(),
        ));
    }
    let split = encoded.len() - 4;
    let payload = &encoded[..split];
    let stored_crc = u32::from_le_bytes(encoded[split..].try_into().expect("4-byte trailer"));
    let computed_crc = crc32c::crc32c(payload);
    if stored_crc != computed_crc {
        return Err(FormatError::ChecksumMismatch(format!(
            "brick crc expected {stored_crc:#010x}, got {computed_crc:#010x}"
        )));
    }
    let decoded = zstd::bulk::decompress(payload, expected_len)
        .map_err(|e| FormatError::Codec(e.to_string()))?;
    if decoded.len() != expected_len {
        return Err(FormatError::Codec(format!(
            "decoded brick length {} != expected {expected_len}",
            decoded.len()
        )));
    }
    Ok(decoded)
}

pub fn decode_brick_bytes(
    encoded: &[u8],
    intensity_type: IntensityType,
) -> Result<Vec<u8>, FormatError> {
    decode_raw_bytes(encoded, intensity_type.payload_bytes())
}

pub fn decode_boundary_brick_bytes(
    encoded: &[u8],
    intensity_type: IntensityType,
) -> Result<(Vec<u8>, Vec<u32>), FormatError> {
    if encoded.len() < 14 {
        return Err(FormatError::Codec(
            "boundary brick payload truncated".to_string(),
        ));
    }
    let scalar_len = u32::from_le_bytes(encoded[0..4].try_into().expect("scalar_len")) as usize;
    let scalar_end = 4usize
        .checked_add(scalar_len)
        .ok_or_else(|| FormatError::Codec("boundary scalar length overflow".to_string()))?;
    if scalar_len < 5 || scalar_end + 5 > encoded.len() {
        return Err(FormatError::Codec(
            "boundary brick split out of bounds".to_string(),
        ));
    }
    let scalar = decode_raw_bytes(&encoded[4..scalar_end], intensity_type.payload_bytes())?;
    let mask_bytes = decode_raw_bytes(&encoded[scalar_end..], BRICK_MASK_BYTES)?;
    let mut words = Vec::with_capacity(BRICK_MASK_WORDS);
    for &chunk in mask_bytes.as_chunks::<4>().0 {
        words.push(u32::from_le_bytes(chunk));
    }
    Ok((scalar, words))
}
