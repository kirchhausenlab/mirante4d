use crate::error::PackagingError;
use crate::tiff_source::decode_result_to_f32;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use tiff::decoder::{ChunkType, Decoder};

pub(crate) fn read_band_from_decoder(
    dec: &mut Decoder<BufReader<File>>,
    path: &Path,
    expected_w: u32,
    expected_h: u32,
    target_ifd: usize,
    y_start: u32,
    y_end: u32,
) -> Result<Vec<f32>, PackagingError> {
    let (w, h) = dec.dimensions().map_err(|e| PackagingError::Tiff {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    if w != expected_w || h != expected_h {
        return Err(PackagingError::Tiff {
            path: path.to_path_buf(),
            message: format!(
                "IFD {target_ifd} dimensions ({w}x{h}) do not match expected ({expected_w}x{expected_h})"
            ),
        });
    }

    match dec.get_chunk_type() {
        ChunkType::Strip => read_strip_band(
            dec, path, expected_w, expected_h, target_ifd, y_start, y_end,
        ),
        ChunkType::Tile => read_tile_band(dec, path, expected_w, expected_h, y_start, y_end),
    }
}

fn read_strip_band(
    dec: &mut Decoder<BufReader<File>>,
    path: &Path,
    expected_w: u32,
    expected_h: u32,
    target_ifd: usize,
    y_start: u32,
    y_end: u32,
) -> Result<Vec<f32>, PackagingError> {
    let total_chunks = dec.strip_count().map_err(|e| PackagingError::Tiff {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    let (_cw, rows_per_strip) = dec.chunk_dimensions();
    if rows_per_strip == 0 || rows_per_strip >= expected_h || total_chunks <= 1 {
        let result = dec.read_image().map_err(|e| PackagingError::Tiff {
            path: path.to_path_buf(),
            message: e.to_string(),
        })?;
        let full = decode_result_to_f32(result, path)?;
        let expected_pixels = (expected_w as usize)
            .checked_mul(expected_h as usize)
            .ok_or_else(|| PackagingError::Tiff {
                path: path.to_path_buf(),
                message: "plane pixel count overflow".into(),
            })?;
        if full.len() != expected_pixels {
            return Err(PackagingError::Tiff {
                path: path.to_path_buf(),
                message: format!(
                    "IFD {target_ifd} decoded {} pixels, expected {expected_pixels} ({expected_w}x{expected_h})",
                    full.len()
                ),
            });
        }
        let w_usize = expected_w as usize;
        return Ok(full[(y_start as usize) * w_usize..(y_end as usize) * w_usize].to_vec());
    }

    let first_strip = y_start / rows_per_strip;
    let last_strip = (y_end - 1) / rows_per_strip;
    if last_strip >= total_chunks {
        return Err(PackagingError::Tiff {
            path: path.to_path_buf(),
            message: format!(
                "strip index {last_strip} out of bounds for {total_chunks} strips (rows_per_strip={rows_per_strip})"
            ),
        });
    }

    let w_usize = expected_w as usize;
    let band_pixels = ((y_end - y_start) as usize)
        .checked_mul(w_usize)
        .ok_or_else(|| PackagingError::Tiff {
            path: path.to_path_buf(),
            message: "band pixel count overflow".into(),
        })?;
    let mut out = vec![0.0f32; band_pixels];

    for strip_idx in first_strip..=last_strip {
        let (cw, ch) = dec.chunk_data_dimensions(strip_idx);
        if cw != expected_w || ch == 0 {
            return Err(PackagingError::Tiff {
                path: path.to_path_buf(),
                message: format!(
                    "unexpected strip {strip_idx} dimensions ({cw}x{ch}) for width {expected_w}"
                ),
            });
        }
        let strip_y0 =
            strip_idx
                .checked_mul(rows_per_strip)
                .ok_or_else(|| PackagingError::Tiff {
                    path: path.to_path_buf(),
                    message: format!("strip {strip_idx} row offset overflow"),
                })?;
        let strip_y1 = strip_y0
            .checked_add(ch)
            .ok_or_else(|| PackagingError::Tiff {
                path: path.to_path_buf(),
                message: format!("strip {strip_idx} row end overflow"),
            })?;
        if strip_y1 > expected_h {
            return Err(PackagingError::Tiff {
                path: path.to_path_buf(),
                message: format!(
                    "strip {strip_idx} exceeds image height ({strip_y1} > {expected_h})"
                ),
            });
        }
        let decoded = dec
            .read_chunk(strip_idx)
            .map_err(|e| PackagingError::Tiff {
                path: path.to_path_buf(),
                message: e.to_string(),
            })?;
        let chunk_f32 = decode_result_to_f32(decoded, path)?;
        let expected_chunk = (cw as usize) * (ch as usize);
        if chunk_f32.len() != expected_chunk {
            return Err(PackagingError::Tiff {
                path: path.to_path_buf(),
                message: format!(
                    "strip {strip_idx} decoded {} pixels, expected {expected_chunk}",
                    chunk_f32.len()
                ),
            });
        }
        let copy_y0 = y_start.max(strip_y0);
        let copy_y1 = y_end.min(strip_y1);
        let src_off = ((copy_y0 - strip_y0) as usize) * w_usize;
        let dst_off = ((copy_y0 - y_start) as usize) * w_usize;
        let len = ((copy_y1 - copy_y0) as usize) * w_usize;
        out[dst_off..dst_off + len].copy_from_slice(&chunk_f32[src_off..src_off + len]);
    }
    Ok(out)
}

fn read_tile_band(
    dec: &mut Decoder<BufReader<File>>,
    path: &Path,
    expected_w: u32,
    expected_h: u32,
    y_start: u32,
    y_end: u32,
) -> Result<Vec<f32>, PackagingError> {
    let total_chunks = dec.tile_count().map_err(|e| PackagingError::Tiff {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    let (tile_w, tile_h) = dec.chunk_dimensions();
    if tile_w == 0 || tile_h == 0 {
        return Err(PackagingError::Tiff {
            path: path.to_path_buf(),
            message: format!("invalid TIFF tile dimensions ({tile_w}x{tile_h})"),
        });
    }
    let tiles_across = expected_w.div_ceil(tile_w);
    let tiles_down = expected_h.div_ceil(tile_h);
    let expected_tiles = tiles_across.checked_mul(tiles_down);
    if expected_tiles.is_none_or(|n| n > total_chunks) {
        return Err(PackagingError::Tiff {
            path: path.to_path_buf(),
            message: format!(
                "TIFF tile count {total_chunks} is smaller than grid ({tiles_across}x{tiles_down})"
            ),
        });
    }

    let first_ty = y_start / tile_h;
    let last_ty = (y_end - 1) / tile_h;
    let w_usize = expected_w as usize;
    let band_pixels = ((y_end - y_start) as usize)
        .checked_mul(w_usize)
        .ok_or_else(|| PackagingError::Tiff {
            path: path.to_path_buf(),
            message: "band pixel count overflow".into(),
        })?;
    let mut out = vec![0.0f32; band_pixels];

    for ty in first_ty..=last_ty {
        let tile_y0 = ty * tile_h;
        for tx in 0..tiles_across {
            let chunk_idx = ty * tiles_across + tx;
            let tile_x0 = tx * tile_w;
            let (cw, ch) = dec.chunk_data_dimensions(chunk_idx);
            let x_ok = tile_x0.checked_add(cw).is_some_and(|e| e <= expected_w);
            let y_ok = tile_y0.checked_add(ch).is_some_and(|e| e <= expected_h);
            if cw == 0 || ch == 0 || !x_ok || !y_ok {
                return Err(PackagingError::Tiff {
                    path: path.to_path_buf(),
                    message: format!(
                        "invalid tile {chunk_idx} region ({tile_x0},{tile_y0})+{cw}x{ch} in {expected_w}x{expected_h}"
                    ),
                });
            }
            let decoded = dec
                .read_chunk(chunk_idx)
                .map_err(|e| PackagingError::Tiff {
                    path: path.to_path_buf(),
                    message: e.to_string(),
                })?;
            let chunk_f32 = decode_result_to_f32(decoded, path)?;
            let cw_usize = cw as usize;
            let expected_chunk = cw_usize * (ch as usize);
            if chunk_f32.len() != expected_chunk {
                return Err(PackagingError::Tiff {
                    path: path.to_path_buf(),
                    message: format!(
                        "tile {chunk_idx} decoded {} pixels, expected {expected_chunk}",
                        chunk_f32.len()
                    ),
                });
            }
            let copy_y0 = y_start.max(tile_y0);
            let copy_y1 = y_end.min(tile_y0 + ch);
            for y in copy_y0..copy_y1 {
                let src_off = ((y - tile_y0) as usize) * cw_usize;
                let dst_off = ((y - y_start) as usize) * w_usize + (tile_x0 as usize);
                out[dst_off..dst_off + cw_usize]
                    .copy_from_slice(&chunk_f32[src_off..src_off + cw_usize]);
            }
        }
    }
    Ok(out)
}
