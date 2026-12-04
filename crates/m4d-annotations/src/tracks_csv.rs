use crate::error::AnnotationError;
use crate::tracks::{TrackChannel, TracksStore};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;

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
        .map(|h| h.trim().to_ascii_lowercase())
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

    let channel = store.create_channel(channel_name)?;
    let mut ext_to_internal: HashMap<String, u32> = HashMap::new();
    let mut point_count = 0usize;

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
        let z = col_z
            .and_then(|c| rec.get(c))
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        if !t_f.is_finite() || t_f < 0.0 || !x.is_finite() || !y.is_finite() || !z.is_finite() {
            continue;
        }
        let parent_id = col_parent
            .and_then(|c| rec.get(c))
            .and_then(|s| ext_to_internal.get(s.trim()).copied());
        let name_opt = col_name
            .and_then(|c| rec.get(c))
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let track_id = if let Some(&id) = ext_to_internal.get(ext_id) {
            id
        } else {
            let fallback_name = format!("Track {ext_id}");
            let tr = store.create_track(
                channel.id,
                Some(name_opt.unwrap_or(&fallback_name)),
                parent_id,
            )?;
            ext_to_internal.insert(ext_id.to_string(), tr.id);
            tr.id
        };
        store.set_point(track_id, t_f.round() as u32, [x, y, z])?;
        point_count += 1;
    }

    Ok((channel, point_count))
}

pub fn export_tracks_csv(
    store: &TracksStore,
    channel_id: u32,
    destination: &Path,
) -> Result<usize, AnnotationError> {
    let parent = destination.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| AnnotationError::io(parent, e))?;
    let tmp = parent.join(format!(".tracks-export-{}.csv", uuid::Uuid::new_v4()));

    let tracks = store.list_tracks(channel_id)?;
    let track_meta: HashMap<u32, (String, Option<u32>)> = tracks
        .into_iter()
        .map(|tr| (tr.id, (tr.name, tr.parent_id)))
        .collect();
    let points = store.points_for_channel(channel_id)?;

    let res = (|| -> Result<usize, AnnotationError> {
        let file = File::create(&tmp).map_err(|e| AnnotationError::io(&tmp, e))?;
        let mut wtr = csv::Writer::from_writer(BufWriter::new(file));
        wtr.write_record(["track_id", "t", "x", "y", "z", "parent_id", "name"])?;
        for p in &points {
            let (name, parent) = track_meta
                .get(&p.track_id)
                .map(|(n, pid)| (n.as_str(), pid.map(|v| v.to_string()).unwrap_or_default()))
                .unwrap_or(("", String::new()));
            wtr.write_record([
                p.track_id.to_string(),
                p.t.to_string(),
                format!("{:.6}", p.x),
                format!("{:.6}", p.y),
                format!("{:.6}", p.z),
                parent,
                name.to_string(),
            ])?;
        }
        wtr.flush().map_err(|e| AnnotationError::io(&tmp, e))?;
        Ok(points.len())
    })();

    let count = match res {
        Ok(n) => n,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
    };
    fs::rename(&tmp, destination).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        AnnotationError::io(destination, e)
    })?;
    Ok(count)
}

fn find_col(headers: &[String], candidates: &[&str]) -> Option<usize> {
    for &cand in candidates {
        if let Some(pos) = headers.iter().position(|h| h == cand) {
            return Some(pos);
        }
    }
    None
}
