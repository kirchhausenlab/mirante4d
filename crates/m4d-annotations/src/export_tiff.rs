use crate::error::AnnotationError;
use crate::labels::{LABEL_CHUNK_DIM, LabelChunkKey, SegmentationStore};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use tiff::encoder::TiffEncoder;
use tiff::encoder::colortype::Gray16;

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
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;

    let tmp = parent.join(format!(".labels-export-{}.tif", uuid::Uuid::new_v4()));
    let occupied: HashSet<[u32; 3]> = store
        .list_occupied_l0_chunks(channel_id, t)?
        .into_iter()
        .map(|k| [k.bx, k.by, k.bz])
        .collect();

    let res = (|| -> Result<(), AnnotationError> {
        let file = File::create(&tmp).map_err(|e| AnnotationError::io(&tmp, e))?;
        let mut enc = TiffEncoder::new(BufWriter::new(file))
            .map_err(|e| AnnotationError::Tiff(e.to_string()))?;

        let mut plane = vec![0u16; (nx as usize) * (ny as usize)];
        for z in 0..nz {
            fill_label_plane(store, channel_id, t, z, &occupied, &mut plane)?;
            let img = enc
                .new_image::<Gray16>(nx, ny)
                .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
            img.write_data(&plane)
                .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
        }
        Ok(())
    })();

    if let Err(err) = res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    fs::rename(&tmp, destination).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        AnnotationError::io(destination, e)
    })?;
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

    match layout {
        TiffExportLayout::Stack3D => {
            if start_t == end_t {
                export_labels_tiff_16bit(store, channel_id, start_t, destination)?;
                Ok(1)
            } else {
                fs::create_dir_all(destination).map_err(|e| AnnotationError::io(destination, e))?;
                let mut count = 0usize;
                for t in start_t..=end_t {
                    let path = destination.join(format!("{base_name}_t{t:04}.tif"));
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
                        destination.join(format!("{base_name}_z{z:04}.tif"))
                    } else {
                        destination.join(format!("{base_name}_t{t:04}_z{z:04}.tif"))
                    };
                    let file = File::create(&path).map_err(|e| AnnotationError::io(&path, e))?;
                    let mut enc = TiffEncoder::new(BufWriter::new(file))
                        .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
                    let img = enc
                        .new_image::<Gray16>(nx, ny)
                        .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
                    img.write_data(&plane)
                        .map_err(|e| AnnotationError::Tiff(e.to_string()))?;
                    count += 1;
                }
            }
            Ok(count)
        }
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
