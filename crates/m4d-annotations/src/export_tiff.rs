use crate::error::AnnotationError;
use crate::labels::{LABEL_CHUNK_DIM, LabelChunkKey, SegmentationStore};
use m4d_format::os::sync_parent_dir;
use std::collections::HashSet;
use std::fs;
use std::io::{BufWriter, Seek, Write};
use std::path::Path;
use tempfile::NamedTempFile;
use tiff::encoder::colortype::Gray16;
use tiff::encoder::{TiffEncoder, TiffKind, TiffKindBig, TiffKindStandard};

const BIGTIFF_THRESHOLD_BYTES: u64 = 3_500_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TiffExportLayout {
    Stack3D,
    Slices2D,
}

pub fn export_labels_tiff_16bit(
    store: &mut SegmentationStore,
    channel_id: u32,
    t: u32,
    destination: &Path,
) -> Result<(), AnnotationError> {
    let [nx, ny, nz] = store.dimensions_xyz();
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;

    let occupied: HashSet<[u32; 3]> = store
        .list_occupied_l0_chunks(channel_id, t)?
        .into_iter()
        .map(|k| [k.bx, k.by, k.bz])
        .collect();

    let estimated_bytes = u64::from(nx)
        .saturating_mul(u64::from(ny))
        .saturating_mul(u64::from(nz))
        .saturating_mul(2)
        .saturating_add(u64::from(nz).saturating_mul(512));
    let mut tmp = NamedTempFile::new_in(parent).map_err(|e| AnnotationError::io(parent, e))?;
    {
        let mut bw = BufWriter::new(tmp.as_file_mut());
        if estimated_bytes > BIGTIFF_THRESHOLD_BYTES {
            write_label_stack::<_, TiffKindBig>(
                &mut bw, store, channel_id, t, nx, ny, nz, &occupied,
            )?;
        } else {
            write_label_stack::<_, TiffKindStandard>(
                &mut bw, store, channel_id, t, nx, ny, nz, &occupied,
            )?;
        }
        bw.flush()
            .map_err(|e| AnnotationError::io(destination, e))?;
    }
    tmp.as_file()
        .sync_all()
        .map_err(|e| AnnotationError::io(tmp.path(), e))?;
    tmp.persist(destination)
        .map_err(|e| AnnotationError::io(destination, e.error))?;
    let _ = sync_parent_dir(destination);
    Ok(())
}

pub fn export_labels_tiff_range(
    store: &mut SegmentationStore,
    channel_id: u32,
    first_t: u32,
    last_t: u32,
    layout: TiffExportLayout,
    destination: &Path,
    base_name: &str,
) -> Result<usize, AnnotationError> {
    let start_t = first_t.min(last_t);
    let end_t = first_t.max(last_t);
    let [nx, ny, nz] = store.dimensions_xyz();
    let safe_base = sanitize_base_name(base_name);

    match layout {
        TiffExportLayout::Stack3D => {
            if start_t == end_t {
                export_labels_tiff_16bit(store, channel_id, start_t, destination)?;
                Ok(1)
            } else {
                fs::create_dir_all(destination).map_err(|e| AnnotationError::io(destination, e))?;
                let mut count = 0usize;
                for t in start_t..=end_t {
                    let path = destination.join(format!("{safe_base}_t{t:04}.tif"));
                    export_labels_tiff_16bit(store, channel_id, t, &path)?;
                    count += 1;
                }
                Ok(count)
            }
        }
        TiffExportLayout::Slices2D => {
            fs::create_dir_all(destination).map_err(|e| AnnotationError::io(destination, e))?;
            let mut plane = vec![0u16; (nx as usize) * (ny as usize)];
            let mut count = 0usize;
            for t in start_t..=end_t {
                let occupied: HashSet<[u32; 3]> = store
                    .list_occupied_l0_chunks(channel_id, t)?
                    .into_iter()
                    .map(|k| [k.bx, k.by, k.bz])
                    .collect();
                for z in 0..nz {
                    fill_label_plane(store, channel_id, t, z, &occupied, &mut plane)?;
                    let path = if start_t == end_t {
                        destination.join(format!("{safe_base}_z{z:04}.tif"))
                    } else {
                        destination.join(format!("{safe_base}_t{t:04}_z{z:04}.tif"))
                    };
                    write_single_plane_tiff_atomic(destination, &path, nx, ny, &plane)?;
                    count += 1;
                }
            }
            Ok(count)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_label_stack<W: Write + Seek, K: TiffKind>(
    writer: &mut W,
    store: &mut SegmentationStore,
    channel_id: u32,
    t: u32,
    nx: u32,
    ny: u32,
    nz: u32,
    occupied: &HashSet<[u32; 3]>,
) -> Result<(), AnnotationError> {
    let mut enc = TiffEncoder::<_, K>::new_generic(writer)
        .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
    let mut plane = vec![0u16; (nx as usize) * (ny as usize)];
    for z in 0..nz {
        fill_label_plane(store, channel_id, t, z, occupied, &mut plane)?;
        let img = enc
            .new_image::<Gray16>(nx, ny)
            .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
        img.write_data(&plane)
            .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
    }
    Ok(())
}

fn write_single_plane<W: Write + Seek, K: TiffKind>(
    writer: &mut W,
    nx: u32,
    ny: u32,
    plane: &[u16],
) -> Result<(), AnnotationError> {
    let mut enc = TiffEncoder::<_, K>::new_generic(writer)
        .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
    let img = enc
        .new_image::<Gray16>(nx, ny)
        .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
    img.write_data(plane)
        .map_err(|e| AnnotationError::Tiff(e.to_string()))
}

fn write_single_plane_tiff_atomic(
    dir: &Path,
    destination: &Path,
    nx: u32,
    ny: u32,
    plane: &[u16],
) -> Result<(), AnnotationError> {
    let estimated_bytes = u64::from(nx)
        .saturating_mul(u64::from(ny))
        .saturating_mul(2)
        .saturating_add(512);
    let mut tmp = NamedTempFile::new_in(dir).map_err(|e| AnnotationError::io(dir, e))?;
    {
        let mut bw = BufWriter::new(tmp.as_file_mut());
        if estimated_bytes > BIGTIFF_THRESHOLD_BYTES {
            write_single_plane::<_, TiffKindBig>(&mut bw, nx, ny, plane)?;
        } else {
            write_single_plane::<_, TiffKindStandard>(&mut bw, nx, ny, plane)?;
        }
        bw.flush()
            .map_err(|e| AnnotationError::io(destination, e))?;
    }
    tmp.as_file()
        .sync_all()
        .map_err(|e| AnnotationError::io(tmp.path(), e))?;
    tmp.persist(destination)
        .map_err(|e| AnnotationError::io(destination, e.error))?;
    let _ = sync_parent_dir(destination);
    Ok(())
}

fn sanitize_base_name(raw: &str) -> String {
    let mut cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "_");
    }
    let trimmed = cleaned.trim_matches(|c| c == '.' || c == '_');
    if trimmed.is_empty() {
        "labels".to_string()
    } else {
        trimmed.to_string()
    }
}

fn fill_label_plane(
    store: &mut SegmentationStore,
    channel_id: u32,
    t: u32,
    z: u32,
    occupied: &HashSet<[u32; 3]>,
    plane: &mut [u16],
) -> Result<(), AnnotationError> {
    let [nx, ny, _] = store.dimensions_xyz();
    let gx = nx.div_ceil(LABEL_CHUNK_DIM);
    let gy = ny.div_ceil(LABEL_CHUNK_DIM);
    plane.fill(0);
    let bz = z / LABEL_CHUNK_DIM;
    let lz = (z % LABEL_CHUNK_DIM) as usize;
    for by in 0..gy {
        for bx in 0..gx {
            if !occupied.contains(&[bx, by, bz]) {
                continue;
            }
            let chunk = store.read_chunk(LabelChunkKey {
                channel: channel_id,
                t,
                lod: 0,
                bx,
                by,
                bz,
            })?;
            let y0 = by * LABEL_CHUNK_DIM;
            let x0 = bx * LABEL_CHUNK_DIM;
            let y_lim = (y0 + LABEL_CHUNK_DIM).min(ny);
            let x_lim = (x0 + LABEL_CHUNK_DIM).min(nx);
            for y in y0..y_lim {
                let ly = (y - y0) as usize;
                let src_off = (lz * 64 + ly) * 64;
                let dst_off = (y as usize) * (nx as usize) + (x0 as usize);
                let copy_w = (x_lim - x0) as usize;
                plane[dst_off..dst_off + copy_w].copy_from_slice(&chunk[src_off..src_off + copy_w]);
            }
        }
    }
    Ok(())
}
