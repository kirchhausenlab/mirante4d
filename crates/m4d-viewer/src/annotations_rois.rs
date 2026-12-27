use crate::annotations::AnnotationBridge;
use crate::roi_jobs::{LiveProfileRequest, MeasureJobKind};
use crate::roi_results::{MeasureRow, PlotData};
use m4d_annotations::{
    ActiveRoi, AnnotationError, FijiDatasetContext, FijiExportResult, FijiImportResult,
    RoiImportSpec, RoiRecord, RoiShape, RoiStore, SegmentationStore, export_fiji_path,
    import_fiji_path,
};
use m4d_format::PackageReader;
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UndoDomain {
    Seg,
    Tracks,
    Roi,
}

impl AnnotationBridge {
    pub(crate) fn seg_write(&mut self) -> Option<&mut SegmentationStore> {
        self.roi_jobs.cancel_seg_measure_and_wait();
        self.seg.as_mut()
    }

    pub fn stop_all_roi_workers_and_join(&mut self) {
        self.roi_jobs.stop_all_and_join();
    }

    pub fn cancel_seg_measure_job_and_wait(&mut self) {
        self.roi_jobs.cancel_seg_measure_and_wait();
    }

    pub fn is_measure_running(&self) -> bool {
        self.roi_jobs.is_measure_running()
    }

    pub fn is_live_profile_pending(&self) -> bool {
        self.roi_jobs.is_live_profile_pending()
    }

    pub fn last_live_plot(&self) -> Option<&PlotData> {
        self.roi_jobs.last_live_plot.as_ref()
    }

    pub fn clear_live_plot(&mut self) {
        self.roi_jobs.clear_live_plot();
    }

    pub fn start_measure_job(
        &mut self,
        reader: Arc<PackageReader>,
        kind: MeasureJobKind,
        spacing_um: [f64; 3],
        unit_scale: f64,
        unit_symbol: String,
    ) -> bool {
        if matches!(kind, MeasureJobKind::SegLabels { .. })
            && (self.has_active_seg_stroke() || self.is_seg_job_running())
        {
            return false;
        }
        self.roi_jobs
            .start_measure(reader, kind, spacing_um, unit_scale, unit_symbol)
    }

    pub fn poll_measure_job(&mut self) -> Option<Result<Vec<MeasureRow>, AnnotationError>> {
        let res = self.roi_jobs.poll_measure()?;
        if let Ok(ref rows) = res {
            self.measure_results.push_rows(rows.clone());
            self.last_op_summary = Some(format!("Measured {} row(s)", rows.len()));
        } else if let Err(ref err) = res {
            self.last_op_summary = Some(format!("Measure failed: {err}"));
        }
        Some(res)
    }

    pub fn submit_live_profile(&mut self, req: LiveProfileRequest) {
        self.roi_jobs.submit_live_profile(req);
    }

    pub fn poll_live_profile(&mut self) -> Option<Result<PlotData, AnnotationError>> {
        self.roi_jobs.poll_live_profile()
    }

    pub fn rois(&self) -> Option<&RoiStore> {
        self.rois.as_ref()
    }

    pub fn rois_mut(&mut self) -> Option<&mut RoiStore> {
        self.rois.as_mut()
    }

    pub fn active_roi(&self) -> Option<&ActiveRoi> {
        self.rois.as_ref()?.active_roi()
    }

    pub fn roi_records(&self) -> Vec<RoiRecord> {
        self.rois
            .as_ref()
            .and_then(|s| s.list_rois().ok())
            .unwrap_or_default()
    }

    pub fn is_active_roi_locked(&self) -> bool {
        let Some(linked) = self.active_roi().and_then(|a| a.linked_saved_id) else {
            return false;
        };
        self.rois
            .as_ref()
            .and_then(|s| s.get_roi(linked).ok().flatten())
            .is_some_and(|r| r.locked)
    }

    pub fn add_active_roi_to_manager(&mut self) -> Result<Option<RoiRecord>, AnnotationError> {
        let Some(active) = self.active_roi().cloned() else {
            return Ok(None);
        };
        let store = self
            .rois
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("rois not initialized".into()))?;
        let rec = store.add_roi(None, active.shape, active.timepoint, None, true)?;
        self.last_op_summary = Some(format!("Added {}", rec.name));
        Ok(Some(rec))
    }

    pub fn update_linked_roi_from_active(&mut self) -> Result<Option<RoiRecord>, AnnotationError> {
        let Some(active) = self.active_roi().cloned() else {
            return Ok(None);
        };
        let Some(id) = active.linked_saved_id else {
            return Ok(None);
        };
        let store = self
            .rois
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("rois not initialized".into()))?;
        let rec = store.update_roi_geometry(id, active.shape, active.timepoint)?;
        self.last_op_summary = Some(format!("Updated {}", rec.name));
        Ok(Some(rec))
    }

    pub fn dismiss_active_roi(&mut self) {
        if let Some(store) = self.rois.as_mut() {
            store.set_active_roi_undoable(None);
        }
    }

    pub fn set_active_roi_shape_live(&mut self, shape: RoiShape) {
        if let Some(store) = self.rois.as_mut()
            && let Some(mut active) = store.active_roi().cloned()
        {
            active.shape = shape;
            store.set_active_roi_live(Some(active));
        }
    }

    pub fn set_active_roi_timepoint(&mut self, timepoint: Option<u32>) {
        if let Some(store) = self.rois.as_mut()
            && let Some(mut active) = store.active_roi().cloned()
        {
            active.timepoint = timepoint;
            store.set_active_roi_undoable(Some(active));
        }
    }

    pub fn commit_active_roi_edit(&mut self, before: Option<ActiveRoi>, after: Option<ActiveRoi>) {
        if let Some(store) = self.rois.as_mut() {
            store.commit_active_roi_edit(before, after);
        }
    }

    pub fn save_rois_sqlite(&mut self, dest: &Path) -> Result<(), AnnotationError> {
        let store = self
            .rois
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("rois not initialized".into()))?;
        store.save_atomic(dest)?;
        store.mark_clean();
        self.last_rois_save_path = Some(dest.to_path_buf());
        Ok(())
    }

    pub fn load_rois_sqlite(&mut self, src: &Path) -> Result<Vec<RoiRecord>, AnnotationError> {
        let store = self
            .rois
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("rois not initialized".into()))?;
        let loaded = store.import_sqlite(src)?;
        self.last_rois_save_path = Some(src.to_path_buf());
        Ok(loaded)
    }

    pub fn import_fiji_rois(
        &mut self,
        src: &Path,
        default_z: u32,
    ) -> Result<FijiImportResult, AnnotationError> {
        let ctx = FijiDatasetContext {
            dims_xyz: self.manifest.dimensions_xyz,
            spacing_um: self.manifest.effective_spacing_micrometers(),
            timepoint_count: self.manifest.timepoint_count,
            default_z,
        };
        let res = import_fiji_path(src, ctx)?;
        if !res.items.is_empty() {
            let specs: Vec<RoiImportSpec> = res
                .items
                .iter()
                .map(|it| RoiImportSpec {
                    name: it.name.clone(),
                    shape: it.shape,
                    timepoint: it.timepoint,
                    color_rgb: it.color_rgb,
                })
                .collect();
            let store = self
                .rois
                .as_mut()
                .ok_or_else(|| AnnotationError::InvalidInput("rois not initialized".into()))?;
            store.insert_batch(specs, true)?;
        }
        Ok(res)
    }

    pub fn export_fiji_rois(
        &self,
        dest: &Path,
        default_z: u32,
    ) -> Result<FijiExportResult, AnnotationError> {
        let ctx = FijiDatasetContext {
            dims_xyz: self.manifest.dimensions_xyz,
            spacing_um: self.manifest.effective_spacing_micrometers(),
            timepoint_count: self.manifest.timepoint_count,
            default_z,
        };
        let rois = self.roi_records();
        export_fiji_path(dest, &rois, ctx)
    }

    pub fn can_undo_any(&self) -> bool {
        self.top_undo_domain().is_some()
    }

    pub fn can_redo_any(&self) -> bool {
        self.top_redo_domain().is_some()
    }

    fn top_undo_domain(&self) -> Option<UndoDomain> {
        let seg_seq = self.seg.as_ref().and_then(|s| s.top_undo_seq());
        let tr_seq = self.tracks.as_ref().and_then(|t| t.top_undo_seq());
        let roi_seq = self.rois.as_ref().and_then(|r| r.top_undo_seq());
        [
            seg_seq.map(|s| (s, UndoDomain::Seg)),
            tr_seq.map(|s| (s, UndoDomain::Tracks)),
            roi_seq.map(|s| (s, UndoDomain::Roi)),
        ]
        .into_iter()
        .flatten()
        .max_by_key(|(s, _)| *s)
        .map(|(_, d)| d)
    }

    fn top_redo_domain(&self) -> Option<UndoDomain> {
        let seg_seq = self.seg.as_ref().and_then(|s| s.top_valid_redo_seq());
        let tr_seq = self.tracks.as_ref().and_then(|t| t.top_valid_redo_seq());
        let roi_seq = self.rois.as_ref().and_then(|r| r.top_valid_redo_seq());
        [
            seg_seq.map(|s| (s, UndoDomain::Seg)),
            tr_seq.map(|s| (s, UndoDomain::Tracks)),
            roi_seq.map(|s| (s, UndoDomain::Roi)),
        ]
        .into_iter()
        .flatten()
        .max_by_key(|(s, _)| *s)
        .map(|(_, d)| d)
    }

    pub fn undo_any(&mut self) -> Result<bool, AnnotationError> {
        let Some(domain) = self.top_undo_domain() else {
            return Ok(false);
        };
        match domain {
            UndoDomain::Seg => self.undo_seg(),
            UndoDomain::Tracks => self.undo_tracks(),
            UndoDomain::Roi => match self.rois.as_mut() {
                Some(r) => r.undo(),
                None => Ok(false),
            },
        }
    }

    pub fn redo_any(&mut self) -> Result<bool, AnnotationError> {
        let Some(domain) = self.top_redo_domain() else {
            return Ok(false);
        };
        match domain {
            UndoDomain::Seg => self.redo_seg(),
            UndoDomain::Tracks => self.redo_tracks(),
            UndoDomain::Roi => match self.rois.as_mut() {
                Some(r) => r.redo(),
                None => Ok(false),
            },
        }
    }

    pub fn has_unsaved_rois(&self) -> bool {
        self.rois.as_ref().is_some_and(RoiStore::is_dirty)
    }

    pub fn last_rois_save_path(&self) -> Option<&Path> {
        self.last_rois_save_path.as_deref()
    }

    pub fn rename_seg_channel(&mut self, ch_id: u32, name: &str) -> Result<(), AnnotationError> {
        let seg = self
            .seg_write()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        seg.rename_channel(ch_id, name)
    }

    pub fn seg_db_path(&self) -> Option<std::path::PathBuf> {
        self.session_dir.as_ref().map(|d| d.segmentation_db_path())
    }
}
