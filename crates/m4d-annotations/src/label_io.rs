use crate::error::AnnotationError;
use crate::labels::{LABEL_CHUNK_DIM, LABEL_CHUNK_VOXELS, LabelChunkKey};
use rusqlite::{OptionalExtension, params};

pub(crate) fn downsample_foreground_into(
    child: &[u16],
    parent: &mut [u16],
    child_sub: [u32; 3],
    ratio: [u32; 3],
) {
    let sub_x = LABEL_CHUNK_DIM / ratio[0];
    let sub_y = LABEL_CHUNK_DIM / ratio[1];
    let sub_z = LABEL_CHUNK_DIM / ratio[2];
    let off_x = child_sub[0] * sub_x;
    let off_y = child_sub[1] * sub_y;
    let off_z = child_sub[2] * sub_z;
    let mut samples = [0u16; 8];

    for pz in 0..sub_z {
        for py in 0..sub_y {
            for px in 0..sub_x {
                let mut count = 0usize;
                for sz in 0..ratio[2] {
                    let cz = (pz * ratio[2] + sz) as usize;
                    for sy in 0..ratio[1] {
                        let cy = (py * ratio[1] + sy) as usize;
                        for sx in 0..ratio[0] {
                            let cx = (px * ratio[0] + sx) as usize;
                            let v = child[(cz * 64 + cy) * 64 + cx];
                            if v != 0 && count < 8 {
                                samples[count] = v;
                                count += 1;
                            }
                        }
                    }
                }
                let winner = if count == 0 {
                    0
                } else {
                    foreground_mode(&samples[..count])
                };
                let dx = (off_x + px) as usize;
                let dy = (off_y + py) as usize;
                let dz = (off_z + pz) as usize;
                parent[(dz * 64 + dy) * 64 + dx] = winner;
            }
        }
    }
}

fn foreground_mode(vals: &[u16]) -> u16 {
    let mut best_val = vals[0];
    let mut best_cnt = 1usize;
    for (i, &v) in vals.iter().enumerate() {
        let mut cnt = 1usize;
        for &o in &vals[i + 1..] {
            if o == v {
                cnt += 1;
            }
        }
        if cnt > best_cnt || (cnt == best_cnt && v < best_val) {
            best_cnt = cnt;
            best_val = v;
        }
    }
    best_val
}

pub(crate) fn encode_label_chunk(voxels: &[u16]) -> Result<Vec<u8>, AnnotationError> {
    let mut raw = Vec::with_capacity(voxels.len() * 2);
    for &v in voxels {
        raw.extend_from_slice(&v.to_le_bytes());
    }
    zstd::bulk::compress(&raw, 1)
        .map_err(|e| AnnotationError::InvalidInput(format!("zstd compress failed: {e}")))
}

pub(crate) fn decode_label_chunk(blob: &[u8]) -> Result<Vec<u16>, AnnotationError> {
    let raw = zstd::bulk::decompress(blob, LABEL_CHUNK_VOXELS * 2)
        .map_err(|e| AnnotationError::InvalidInput(format!("zstd decompress failed: {e}")))?;
    let mut out = Vec::with_capacity(LABEL_CHUNK_VOXELS);
    for pair in raw.chunks_exact(2) {
        out.push(u16::from_le_bytes([pair[0], pair[1]]));
    }
    out.resize(LABEL_CHUNK_VOXELS, 0);
    Ok(out)
}

pub(crate) fn read_raw_blob_tx(
    tx: &rusqlite::Transaction<'_>,
    key: LabelChunkKey,
) -> Result<Option<Vec<u8>>, AnnotationError> {
    tx.query_row(
        "SELECT data FROM chunks WHERE channel_id=?1 AND t=?2 AND lod=?3 AND bx=?4 AND by=?5 AND bz=?6",
        params![key.channel, key.t, key.lod, key.bx, key.by, key.bz],
        |r| r.get(0),
    )
    .optional()
    .map_err(Into::into)
}

pub(crate) fn write_raw_blob_tx(
    tx: &rusqlite::Transaction<'_>,
    key: LabelChunkKey,
    blob: Option<&[u8]>,
) -> Result<(), AnnotationError> {
    if let Some(data) = blob {
        tx.execute(
            "INSERT INTO chunks (channel_id, t, lod, bx, by, bz, data)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(channel_id, t, lod, bx, by, bz) DO UPDATE SET data = excluded.data",
            params![key.channel, key.t, key.lod, key.bx, key.by, key.bz, data],
        )?;
    } else {
        tx.execute(
            "DELETE FROM chunks WHERE channel_id=?1 AND t=?2 AND lod=?3 AND bx=?4 AND by=?5 AND bz=?6",
            params![key.channel, key.t, key.lod, key.bx, key.by, key.bz],
        )?;
    }
    Ok(())
}
