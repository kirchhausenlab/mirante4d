use crate::error::AnnotationError;
use crate::labels::{LABEL_CHUNK_DIM, SegmentationStore};
use crate::tracks::{TrackChannel, TracksStore};
use std::collections::{HashMap, HashSet};

pub struct SegToTracksResult {
    pub channel: TrackChannel,
    pub track_count: usize,
    pub point_count: usize,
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

    let channel = tracks.create_channel(target_channel_name)?;
    let mut label_to_track: HashMap<u16, u32> = HashMap::new();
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
            let track_id = if let Some(&tid) = label_to_track.get(&lbl) {
                tid
            } else {
                let (name, col) = label_meta
                    .get(&lbl)
                    .cloned()
                    .unwrap_or_else(|| (format!("Label {lbl}"), [0.8, 0.8, 0.8]));
                let mut tr = tracks.create_track(channel.id, Some(&name), None)?;
                tr.color_override = Some(col);
                tracks.update_track_metadata(&tr)?;
                label_to_track.insert(lbl, tr.id);
                tr.id
            };
            let inv = 1.0 / (cnt as f64);
            tracks.set_point(track_id, t, [sum[0] * inv, sum[1] * inv, sum[2] * inv])?;
            point_count += 1;
        }
    }

    Ok(SegToTracksResult {
        channel,
        track_count: label_to_track.len(),
        point_count,
    })
}
