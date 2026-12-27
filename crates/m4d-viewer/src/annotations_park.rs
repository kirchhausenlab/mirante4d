use crate::annotations::AnnotationBridge;
use crate::roi_jobs::RoiJobPool;
use crate::roi_results::{MeasureConfig, MeasureResultsTable};
use m4d_annotations::{
    ActiveRoi, AnnotationError, AnnotationSessionDir, FillScope, RecoverableSession, RoiStore,
    SegmentationStore, TracksStore, UndoClock,
};
use m4d_format::Manifest;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

pub struct ParkedAnnotations {
    pub(crate) session_dir: Option<AnnotationSessionDir>,
    pub(crate) recoverable: Vec<RecoverableSession>,
    pub(crate) seg_dirty_channels: HashSet<u32>,
    pub(crate) tracks_dirty_channels: HashSet<u32>,
    pub(crate) rois_dirty: bool,
    pub(crate) active_roi: Option<ActiveRoi>,
    pub(crate) show_all_rois: bool,
    pub(crate) show_roi_labels: bool,
    pub(crate) measure_config: MeasureConfig,
    pub(crate) measure_results: MeasureResultsTable,
    pub(crate) active_seg_channel: Option<u32>,
    pub(crate) active_label_id: u16,
    pub(crate) active_track_channel: Option<u32>,
    pub(crate) active_track_id: Option<u32>,
    pub(crate) brush_3d: bool,
    pub(crate) brush_radius: f64,
    pub(crate) brush_physical: bool,
    pub(crate) brush_overwrite_others: bool,
    pub(crate) erase_any_label: bool,
    pub(crate) fill_source_channel: Option<usize>,
    pub(crate) fill_tolerance_pct: f32,
    pub(crate) fill_absolute_mode: bool,
    pub(crate) fill_abs_low_pct: f32,
    pub(crate) fill_abs_high_pct: f32,
    pub(crate) fill_invert: bool,
    pub(crate) fill_max_radius_enabled: bool,
    pub(crate) fill_max_radius: u32,
    pub(crate) fill_overwrite_others: bool,
    pub(crate) fill_scope: FillScope,
    pub(crate) expand_shrink_voxels: i32,
    pub(crate) expand_shrink_overwrite_others: bool,
    pub(crate) morph_radius: f64,
    pub(crate) morph_physical: bool,
    pub(crate) last_seg_save_path: Option<PathBuf>,
    pub(crate) last_tracks_save_path: Option<PathBuf>,
    pub(crate) last_rois_save_path: Option<PathBuf>,
}

impl ParkedAnnotations {
    pub fn has_unsaved_seg(&self) -> bool {
        !self.seg_dirty_channels.is_empty()
    }

    pub fn has_unsaved_tracks(&self) -> bool {
        !self.tracks_dirty_channels.is_empty()
    }

    pub fn has_unsaved_rois(&self) -> bool {
        self.rois_dirty
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.has_unsaved_seg() || self.has_unsaved_tracks() || self.has_unsaved_rois()
    }

    pub fn close_clean(&mut self) {
        if let Some(dir) = self.session_dir.as_mut() {
            dir.mark_clean_close();
        }
        self.session_dir = None;
    }
}

impl AnnotationBridge {
    pub fn park(mut self) -> ParkedAnnotations {
        let _ = self.finish_seg_stroke(false);
        self.stop_all_roi_workers_and_join();
        self.cancel_pending_seg_job_and_wait();
        let seg_dirty_channels = self
            .seg
            .as_ref()
            .map(|s| s.dirty_channels().clone())
            .unwrap_or_default();
        let tracks_dirty_channels = self
            .tracks
            .as_ref()
            .map(|t| t.dirty_channels().clone())
            .unwrap_or_default();
        let rois_dirty = self.rois.as_ref().is_some_and(RoiStore::is_dirty);
        let active_roi = self.rois.as_ref().and_then(|r| r.active_roi().cloned());
        self.seg = None;
        self.tracks = None;
        self.rois = None;
        ParkedAnnotations {
            session_dir: self.session_dir.take(),
            recoverable: std::mem::take(&mut self.recoverable),
            seg_dirty_channels,
            tracks_dirty_channels,
            rois_dirty,
            active_roi,
            show_all_rois: self.show_all_rois,
            show_roi_labels: self.show_roi_labels,
            measure_config: self.measure_config.clone(),
            measure_results: std::mem::take(&mut self.measure_results),
            active_seg_channel: self.active_seg_channel,
            active_label_id: self.active_label_id,
            active_track_channel: self.active_track_channel,
            active_track_id: self.active_track_id,
            brush_3d: self.brush_3d,
            brush_radius: self.brush_radius,
            brush_physical: self.brush_physical,
            brush_overwrite_others: self.brush_overwrite_others,
            erase_any_label: self.erase_any_label,
            fill_source_channel: self.fill_source_channel,
            fill_tolerance_pct: self.fill_tolerance_pct,
            fill_absolute_mode: self.fill_absolute_mode,
            fill_abs_low_pct: self.fill_abs_low_pct,
            fill_abs_high_pct: self.fill_abs_high_pct,
            fill_invert: self.fill_invert,
            fill_max_radius_enabled: self.fill_max_radius_enabled,
            fill_max_radius: self.fill_max_radius,
            fill_overwrite_others: self.fill_overwrite_others,
            fill_scope: self.fill_scope,
            expand_shrink_voxels: self.expand_shrink_voxels,
            expand_shrink_overwrite_others: self.expand_shrink_overwrite_others,
            morph_radius: self.morph_radius,
            morph_physical: self.morph_physical,
            last_seg_save_path: self.last_seg_save_path.take(),
            last_tracks_save_path: self.last_tracks_save_path.take(),
            last_rois_save_path: self.last_rois_save_path.take(),
        }
    }

    pub fn resume(
        package_dir: PathBuf,
        manifest: Manifest,
        mut parked: ParkedAnnotations,
    ) -> Result<Self, (Box<ParkedAnnotations>, AnnotationError)> {
        let clock = UndoClock::new();
        let mut opened_seg = None;
        let mut opened_tracks = None;
        let mut opened_rois = None;
        let mut opened_dir = None;
        let mut active_seg_channel = parked.active_seg_channel;
        let mut active_label_id = parked.active_label_id;
        let mut active_track_channel = parked.active_track_channel;
        let mut active_track_id = parked.active_track_id;

        if let Some(dir) = parked.session_dir.take() {
            let opened =
                (|| -> Result<(SegmentationStore, TracksStore, RoiStore), AnnotationError> {
                    let mut seg = SegmentationStore::open_with_clock(
                        &dir.segmentation_db_path(),
                        manifest.dimensions_xyz,
                        manifest.levels.clone(),
                        clock.clone(),
                    )?;
                    let mut tracks =
                        TracksStore::open_with_clock(&dir.tracks_db_path(), clock.clone())?;
                    let mut rois = RoiStore::open_with_clock(&dir.rois_db_path(), clock.clone())?;
                    if active_seg_channel.is_none() {
                        active_seg_channel = seg.list_channels()?.first().map(|c| c.id);
                        if let Some(ch) = active_seg_channel
                            && let Some(first_lbl) = seg.list_labels(ch)?.first()
                        {
                            active_label_id = first_lbl.label_id;
                        }
                    }
                    if active_track_channel.is_none() {
                        active_track_channel = tracks.list_channels()?.first().map(|c| c.id);
                        if let Some(ch) = active_track_channel {
                            active_track_id = tracks.list_tracks(ch)?.first().map(|t| t.id);
                        }
                    }
                    seg.set_dirty_channels(parked.seg_dirty_channels.clone());
                    tracks.set_dirty_channels(parked.tracks_dirty_channels.clone());
                    rois.set_dirty(parked.rois_dirty);
                    rois.set_active_roi_live(parked.active_roi.clone());
                    Ok((seg, tracks, rois))
                })();
            match opened {
                Ok((seg, tracks, rois)) => {
                    opened_seg = Some(seg);
                    opened_tracks = Some(tracks);
                    opened_rois = Some(rois);
                    opened_dir = Some(dir);
                }
                Err(err) => {
                    parked.session_dir = Some(dir);
                    return Err((Box::new(parked), err));
                }
            }
        }

        let mut bridge = Self {
            package_dir,
            manifest,
            session_dir: opened_dir,
            recoverable: parked.recoverable,
            seg: opened_seg,
            tracks: opened_tracks,
            rois: opened_rois,
            undo_clock: clock,
            roi_jobs: RoiJobPool::default(),
            show_all_rois: parked.show_all_rois,
            show_roi_labels: parked.show_roi_labels,
            measure_config: parked.measure_config,
            measure_results: parked.measure_results,
            active_seg_channel,
            active_label_id,
            active_track_channel,
            active_track_id,
            hovered_track_id: None,
            drag_track_override: None,
            brush_3d: parked.brush_3d,
            brush_radius: parked.brush_radius,
            brush_physical: parked.brush_physical,
            brush_overwrite_others: parked.brush_overwrite_others,
            erase_any_label: parked.erase_any_label,
            fill_source_channel: parked.fill_source_channel,
            fill_tolerance_pct: parked.fill_tolerance_pct,
            fill_absolute_mode: parked.fill_absolute_mode,
            fill_abs_low_pct: parked.fill_abs_low_pct,
            fill_abs_high_pct: parked.fill_abs_high_pct,
            fill_invert: parked.fill_invert,
            fill_max_radius_enabled: parked.fill_max_radius_enabled,
            fill_max_radius: parked.fill_max_radius,
            fill_overwrite_others: parked.fill_overwrite_others,
            fill_scope: parked.fill_scope,
            expand_shrink_voxels: parked.expand_shrink_voxels,
            expand_shrink_overwrite_others: parked.expand_shrink_overwrite_others,
            morph_radius: parked.morph_radius,
            morph_physical: parked.morph_physical,
            last_op_summary: None,
            active_stroke: None,
            pending_job: None,
            dirty_chunks: Vec::new(),
            palette_dirty: true,
            full_sync_needed: true,
            last_synced_t: None,
            last_synced_ch: None,
            synced_label_lods: None,
            last_desired_label_lods: None,
            last_label_atlas_gen: None,
            cached_ch_visible: false,
            cached_visible_labels: HashSet::new(),
            cached_label_names: HashMap::new(),
            cached_label_colors: HashMap::new(),
            last_seg_save_path: parked.last_seg_save_path,
            last_tracks_save_path: parked.last_tracks_save_path,
            last_rois_save_path: parked.last_rois_save_path,
            init_error: None,
            wakeup: None,
        };
        if bridge.session_dir.is_none()
            && bridge.recoverable.is_empty()
            && let Err(err) = bridge.start_fresh()
        {
            bridge.init_error = Some(err.to_string());
        }
        Ok(bridge)
    }
}
