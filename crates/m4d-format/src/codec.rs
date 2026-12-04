use crate::error::FormatError;
use crate::manifest::{BRICK_PAYLOAD_VOXELS, IntensityType};

pub struct EncodedBrickPayload {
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
            bytes: None,
            min_val: u16::from(min_v),
            max_val: u16::from(max_v),
        });
    }
    let compressed = encode_raw_bytes(voxels, zstd_level)?;
    Ok(EncodedBrickPayload {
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
        bytes: Some(compressed),
        min_val: min_v,
        max_val: max_v,
    })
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

pub fn decode_brick_bytes(
    encoded: &[u8],
    intensity_type: IntensityType,
) -> Result<Vec<u8>, FormatError> {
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
    let expected_len = intensity_type.payload_bytes();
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
