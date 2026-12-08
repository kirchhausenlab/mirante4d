use crate::error::AnnotationError;
use crate::labels::{LABEL_CHUNK_DIM, SegmentationStore};
use crate::tracks::{TrackChannel, TracksStore};
use crate::tracks_io::{BulkChannelSpec, BulkTrackSpec, TrackColorInit};
use std::collections::{HashMap, HashSet};

pub struct SegToTracksResult {
    pub channel: TrackChannel,
    pub track_count: usize,
    pub point_count: usize,
}

struct ConvertedTrack {
    name: String,
    color: [f32; 3],
    points: Vec<(u32, [f64; 3])>,
}

pub fn convert_segmentation_to_tracks(
    seg: &mut SegmentationStore,
    tracks: &mut TracksStore,
    seg_channel_id: u32,
    timepoint_count: u32,
    spacing_um: [f64; 3],
    target_channel_name: &str,
    label_filter: Option<&HashSet<u16>>,
) -> Result<SegToTracksResult, AnnotationError> {
    let [nx, ny, nz] = seg.dimensions_xyz();
    let label_meta: HashMap<u16, (String, [f32; 3])> = seg
        .list_labels(seg_channel_id)?
        .into_iter()
        .map(|l| (l.label_id, (l.name, l.color_srgb)))
        .collect();

    let mut label_to_idx: HashMap<u16, usize> = HashMap::new();
    let mut converted: Vec<ConvertedTrack> = Vec::new();
    let mut point_count = 0usize;

    for t in 0..timepoint_count {
        let occupied = seg.list_occupied_l0_chunks(seg_channel_id, t)?;
        if occupied.is_empty() {
            continue;
        }
        let mut accum: HashMap<u16, ([f64; 3], u64)> = HashMap::new();
        for key in occupied {
            let chunk = seg.read_chunk(key)?;
            let x0 = key.bx * LABEL_CHUNK_DIM;
            let y0 = key.by * LABEL_CHUNK_DIM;
            let z0 = key.bz * LABEL_CHUNK_DIM;
            let x_lim = (x0 + LABEL_CHUNK_DIM).min(nx);
            let y_lim = (y0 + LABEL_CHUNK_DIM).min(ny);
            let z_lim = (z0 + LABEL_CHUNK_DIM).min(nz);

            for z in z0..z_lim {
                let lz = (z - z0) as usize;
                let wz = (f64::from(z) + 0.5) * spacing_um[2];
                for y in y0..y_lim {
                    let ly = (y - y0) as usize;
                    let wy = (f64::from(y) + 0.5) * spacing_um[1];
                    let row = (lz * 64 + ly) * 64;
                    for x in x0..x_lim {
                        let lx = (x - x0) as usize;
                        let lbl = chunk[row + lx];
                        if lbl == 0 {
                            continue;
                        }
                        if let Some(allowed) = label_filter
                            && !allowed.contains(&lbl)
                        {
                            continue;
                        }
                        let wx = (f64::from(x) + 0.5) * spacing_um[0];
                        let entry = accum.entry(lbl).or_insert(([0.0; 3], 0));
                        entry.0[0] += wx;
                        entry.0[1] += wy;
                        entry.0[2] += wz;
                        entry.1 += 1;
                    }
                }
            }
        }

        let mut sorted: Vec<(u16, ([f64; 3], u64))> = accum.into_iter().collect();
        sorted.sort_by_key(|(lbl, _)| *lbl);
        for (lbl, (sum, cnt)) in sorted {
            if cnt == 0 {
                continue;
            }
            let idx = if let Some(&existing) = label_to_idx.get(&lbl) {
                existing
            } else {
                let (name, color) = label_meta
                    .get(&lbl)
                    .cloned()
                    .unwrap_or_else(|| (format!("Label {lbl}"), [0.8, 0.8, 0.8]));
                let new_idx = converted.len();
                label_to_idx.insert(lbl, new_idx);
                converted.push(ConvertedTrack {
                    name,
                    color,
                    points: Vec::new(),
                });
                new_idx
            };
            let inv = 1.0 / (cnt as f64);
            converted[idx]
                .points
                .push((t, [sum[0] * inv, sum[1] * inv, sum[2] * inv]));
            point_count += 1;
        }
    }

    let track_count = converted.len();
    let track_specs: Vec<BulkTrackSpec> = converted
        .into_iter()
        .enumerate()
        .map(|(idx, tr)| BulkTrackSpec {
            name: tr.name,
            visible: true,
            locked: false,
            sort_order: idx as i32,
            color: TrackColorInit::Explicit(Some(tr.color)),
            parent_index: None,
            points: tr.points,
        })
        .collect();

    let spec = BulkChannelSpec::default_with_tracks(target_channel_name.to_string(), track_specs);
    let mut created = tracks.insert_bulk_channels(vec![spec], true)?;
    let channel = created
        .pop()
        .ok_or_else(|| AnnotationError::InvalidInput("failed to create track channel".into()))?;

    Ok(SegToTracksResult {
        channel,
        track_count,
        point_count,
    })
}
