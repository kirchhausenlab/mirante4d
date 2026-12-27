use crate::error::AnnotationError;
use crate::rois::{RoiImportSpec, RoiRecord, RoiStore};
use crate::rois_undo::row_to_roi;
use crate::sqlite_util::{open_sqlite_readonly, save_sqlite_atomic};
use std::fs::File;
use std::io::Write;
use std::path::Path;

impl RoiStore {
    pub fn save_atomic(&self, destination: &Path) -> Result<(), AnnotationError> {
        save_sqlite_atomic(&self.conn, destination)
    }

    pub fn import_sqlite(&mut self, src_db: &Path) -> Result<Vec<RoiRecord>, AnnotationError> {
        let src_conn = open_sqlite_readonly(src_db)?;
        let mut stmt = src_conn.prepare(
            "SELECT id, name, kind, ax, ay, az, bx, by, bz, qx, qy, qz, qw, thickness_voxels, timepoint, color_r, color_g, color_b, visible, locked, sort_order
             FROM rois ORDER BY sort_order, id",
        )?;
        let rows = stmt.query_map([], row_to_roi)?;
        let mut items = Vec::new();
        for r in rows {
            let rec = r??;
            items.push(RoiImportSpec {
                name: rec.name,
                shape: rec.shape,
                timepoint: rec.timepoint,
                color_rgb: Some(rec.color_rgb),
            });
        }
        self.insert_batch(items, false)
    }
}

pub fn export_table_csv(
    path: &Path,
    headers: &[&str],
    rows: &[Vec<String>],
) -> Result<(), AnnotationError> {
    let mut writer = csv::Writer::from_path(path)?;
    writer.write_record(headers)?;
    for row in rows {
        writer.write_record(row)?;
    }
    writer.flush().map_err(|e| AnnotationError::io(path, e))?;
    Ok(())
}

pub fn format_table_tsv(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    out.push_str(&headers.join("\t"));
    out.push('\n');
    for row in rows {
        out.push_str(&row.join("\t"));
        out.push('\n');
    }
    out
}

pub fn write_table_tsv(
    path: &Path,
    headers: &[&str],
    rows: &[Vec<String>],
) -> Result<(), AnnotationError> {
    let content = format_table_tsv(headers, rows);
    let mut file = File::create(path).map_err(|e| AnnotationError::io(path, e))?;
    file.write_all(content.as_bytes())
        .map_err(|e| AnnotationError::io(path, e))?;
    file.sync_all().map_err(|e| AnnotationError::io(path, e))?;
    Ok(())
}
