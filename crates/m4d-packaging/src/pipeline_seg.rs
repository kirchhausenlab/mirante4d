use crate::error::PackagingError;
use crate::source::SourceDataset;
use m4d_annotations::{
    LABEL_CHUNK_DIM, LABEL_CHUNK_VOXELS, LabelChunkKey, LabelInfo, SegmentationStore,
    deterministic_label_color,
};
use m4d_format::LevelInfo;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) struct PackagedSegSpec<'a> {
    pub db_path: &'a Path,
    pub label_name: &'a str,
    pub src_c: u32,
    pub dims: [u32; 3],
    pub levels: &'a [LevelInfo],
    pub target_timepoints: u32,
    pub repeat_across_time: bool,
    pub cancel: &'a AtomicBool,
}

pub(crate) fn write_packaged_segmentation(
    source: &SourceDataset,
    spec: &PackagedSegSpec<'_>,
) -> Result<u64, PackagingError> {
    let PackagedSegSpec {
        db_path,
        label_name,
        src_c,
        dims,
        levels,
        target_timepoints,
        repeat_across_time,
        cancel,
    } = *spec;
    let mut store = SegmentationStore::open(db_path, dims, levels.to_vec())
        .map_err(|e| PackagingError::InvalidConfig(e.to_string()))?;
    let ch = store
        .create_channel(label_name)
        .map_err(|e| PackagingError::InvalidConfig(e.to_string()))?;

    let [nx, ny, nz] = dims;
    let src_t_count = source.timepoint_count();
    let mut seen_labels: HashSet<u16> = HashSet::new();
    let mut discarded = 0u64;

    for t in 0..target_timepoints {
        if cancel.load(Ordering::Relaxed) {
            return Err(PackagingError::Cancelled);
        }
        let src_t = if repeat_across_time && src_t_count == 1 {
            0
        } else {
            t.min(src_t_count.saturating_sub(1))
        };
        let mut chunks: HashMap<LabelChunkKey, Vec<u16>> = HashMap::new();
        for z in 0..nz {
            if cancel.load(Ordering::Relaxed) {
                return Err(PackagingError::Cancelled);
            }
            let plane = source.read_plane_f32(src_t, src_c, z)?;
            let bz = z / LABEL_CHUNK_DIM;
            let lz = (z % LABEL_CHUNK_DIM) as usize;
            for y in 0..ny {
                let by = y / LABEL_CHUNK_DIM;
                let ly = (y % LABEL_CHUNK_DIM) as usize;
                let row = &plane[(y * nx) as usize..((y + 1) * nx) as usize];
                for (x, &v) in row.iter().enumerate() {
                    if !v.is_finite() || v <= 0.0 {
                        continue;
                    }
                    let rounded = v.round();
                    if rounded > f32::from(u16::MAX) {
                        discarded += 1;
                        continue;
                    }
                    let lid = rounded as u16;
                    if lid == 0 {
                        continue;
                    }
                    seen_labels.insert(lid);
                    let bx = (x as u32) / LABEL_CHUNK_DIM;
                    let lx = ((x as u32) % LABEL_CHUNK_DIM) as usize;
                    let key = LabelChunkKey {
                        channel: ch.id,
                        t,
                        lod: 0,
                        bx,
                        by,
                        bz,
                    };
                    let buf = chunks
                        .entry(key)
                        .or_insert_with(|| vec![0u16; LABEL_CHUNK_VOXELS]);
                    buf[(lz * 64 + ly) * 64 + lx] = lid;
                }
            }
            if (z % LABEL_CHUNK_DIM == LABEL_CHUNK_DIM - 1 || z + 1 == nz) && !chunks.is_empty() {
                store
                    .write_l0_chunks_no_undo(std::mem::take(&mut chunks))
                    .map_err(|e| PackagingError::InvalidConfig(e.to_string()))?;
            }
        }
    }

    let mut sorted_ids: Vec<u16> = seen_labels.into_iter().collect();
    sorted_ids.sort_unstable();
    for (idx, lid) in sorted_ids.into_iter().enumerate() {
        store
            .upsert_label(&LabelInfo {
                channel_id: ch.id,
                label_id: lid,
                name: format!("Label {lid}"),
                color_srgb: deterministic_label_color(lid),
                visible: true,
                locked: false,
                sort_order: idx as i32,
            })
            .map_err(|e| PackagingError::InvalidConfig(e.to_string()))?;
    }

    store
        .finalize_for_distribution()
        .map_err(|e| PackagingError::InvalidConfig(e.to_string()))?;

    Ok(discarded)
}
