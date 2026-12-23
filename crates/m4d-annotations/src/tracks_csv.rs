use crate::error::AnnotationError;
use crate::tracks::{TrackChannel, TracksStore};
use crate::tracks_io::{BulkChannelSpec, BulkTrackSpec, TrackColorInit};
use m4d_format::os::sync_parent_dir;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::BufWriter;
use std::path::Path;
use tempfile::NamedTempFile;

struct ParsedCsvTrack {
    name: String,
    has_explicit_name: bool,
    parent_ext_id: Option<String>,
    points: BTreeMap<u32, [f64; 3]>,
}

pub fn import_tracks_csv(
    store: &mut TracksStore,
    csv_path: &Path,
    channel_name: &str,
) -> Result<(TrackChannel, usize), AnnotationError> {
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .trim(csv::Trim::All)
        .from_path(csv_path)?;

    let headers: Vec<String> = reader
        .headers()?
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let s = if i == 0 {
                h.trim_start_matches('\u{FEFF}')
            } else {
                h
            };
            s.trim().to_ascii_lowercase()
        })
        .collect();

    let col_track = find_col(&headers, &["track_id", "trackid", "id"])
        .ok_or_else(|| AnnotationError::InvalidInput("CSV missing track_id column".into()))?;
    let col_t = find_col(&headers, &["t", "frame", "time", "timepoint"])
        .ok_or_else(|| AnnotationError::InvalidInput("CSV missing t/frame column".into()))?;
    let col_x = find_col(&headers, &["x", "position_x", "pos_x"])
        .ok_or_else(|| AnnotationError::InvalidInput("CSV missing x column".into()))?;
    let col_y = find_col(&headers, &["y", "position_y", "pos_y"])
        .ok_or_else(|| AnnotationError::InvalidInput("CSV missing y column".into()))?;
    let col_z = find_col(&headers, &["z", "position_z", "pos_z"]);
    let col_parent = find_col(&headers, &["parent_id", "parent"]);
    let col_name = find_col(&headers, &["name", "label"]);

    let mut ext_to_idx: HashMap<String, usize> = HashMap::new();
    let mut parsed: Vec<ParsedCsvTrack> = Vec::new();

    for rec in reader.records() {
        let rec = rec?;
        let Some(ext_id) = rec.get(col_track).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Ok(t_f) = rec.get(col_t).unwrap_or("").parse::<f64>() else {
            continue;
        };
        let Ok(x) = rec.get(col_x).unwrap_or("").parse::<f64>() else {
            continue;
        };
        let Ok(y) = rec.get(col_y).unwrap_or("").parse::<f64>() else {
            continue;
        };
        let z = match col_z.and_then(|c| rec.get(c)).map(str::trim) {
            None | Some("") => 0.0,
            Some(s) => match s.parse::<f64>() {
                Ok(v) if v.is_finite() => v,
                _ => continue,
            },
        };
        if !t_f.is_finite()
            || !(0.0..=f64::from(u32::MAX)).contains(&t_f)
            || !x.is_finite()
            || !y.is_finite()
            || !z.is_finite()
        {
            continue;
        }
        let parent_opt = col_parent
            .and_then(|c| rec.get(c))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let name_opt = col_name
            .and_then(|c| rec.get(c))
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let idx = if let Some(&existing) = ext_to_idx.get(ext_id) {
            let entry = &mut parsed[existing];
            if !entry.has_explicit_name
                && let Some(name) = name_opt
            {
                entry.name = name.to_string();
                entry.has_explicit_name = true;
            }
            if entry.parent_ext_id.is_none()
                && let Some(parent) = parent_opt
            {
                entry.parent_ext_id = Some(parent.to_string());
            }
            existing
        } else {
            let new_idx = parsed.len();
            ext_to_idx.insert(ext_id.to_string(), new_idx);
            parsed.push(ParsedCsvTrack {
                name: name_opt
                    .map(ToString::to_string)
                    .unwrap_or_else(|| format!("Track {ext_id}")),
                has_explicit_name: name_opt.is_some(),
                parent_ext_id: parent_opt.map(ToString::to_string),
                points: BTreeMap::new(),
            });
            new_idx
        };
        let t_u32 = t_f.round().clamp(0.0, f64::from(u32::MAX)) as u32;
        parsed[idx].points.insert(t_u32, [x, y, z]);
    }

    let mut point_count = 0usize;
    let mut track_specs = Vec::with_capacity(parsed.len());
    for (idx, tr) in parsed.into_iter().enumerate() {
        let parent_index = tr
            .parent_ext_id
            .as_deref()
            .and_then(|pid| ext_to_idx.get(pid).copied())
            .filter(|&pidx| pidx != idx);
        point_count += tr.points.len();
        track_specs.push(BulkTrackSpec {
            name: tr.name,
            visible: true,
            locked: false,
            sort_order: idx as i32,
            color: TrackColorInit::Deterministic,
            parent_index,
            points: tr.points.into_iter().collect(),
        });
    }

    let spec = BulkChannelSpec::default_with_tracks(channel_name.to_string(), track_specs);
    let mut created = store.insert_bulk_channels(vec![spec], true)?;
    let channel = created
        .pop()
        .ok_or_else(|| AnnotationError::InvalidInput("failed to create track channel".into()))?;
    Ok((channel, point_count))
}

pub fn export_tracks_csv(
    store: &TracksStore,
    channel_id: u32,
    destination: &Path,
) -> Result<usize, AnnotationError> {
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;

    let tracks = store.list_tracks(channel_id)?;
    let track_meta: HashMap<u32, (String, Option<u32>)> = tracks
        .into_iter()
        .map(|tr| (tr.id, (tr.name, tr.parent_id)))
        .collect();
    let points = store.points_for_channel(channel_id)?;

    let mut tmp = NamedTempFile::new_in(parent).map_err(|e| AnnotationError::io(parent, e))?;
    {
        let mut wtr = csv::Writer::from_writer(BufWriter::new(tmp.as_file_mut()));
        wtr.write_record(["track_id", "t", "x", "y", "z", "parent_id", "name"])?;
        for p in &points {
            let (name, parent_str) = track_meta
                .get(&p.track_id)
                .map(|(n, pid)| (n.as_str(), pid.map(|v| v.to_string()).unwrap_or_default()))
                .unwrap_or(("", String::new()));
            wtr.write_record([
                p.track_id.to_string(),
                p.t.to_string(),
                format!("{:.6}", p.x),
                format!("{:.6}", p.y),
                format!("{:.6}", p.z),
                parent_str,
                name.to_string(),
            ])?;
        }
        wtr.flush()
            .map_err(|e| AnnotationError::io(destination, e))?;
    }
    tmp.as_file()
        .sync_all()
        .map_err(|e| AnnotationError::io(tmp.path(), e))?;
    tmp.persist(destination)
        .map_err(|e| AnnotationError::io(destination, e.error))?;
    let _ = sync_parent_dir(destination);
    Ok(points.len())
}

fn find_col(headers: &[String], candidates: &[&str]) -> Option<usize> {
    for &cand in candidates {
        if let Some(pos) = headers.iter().position(|h| h == cand) {
            return Some(pos);
        }
    }
    None
}
