use crate::seg_stroke::ActiveSegStroke;
use glam::DVec3;
use m4d_annotations::{
    AnnotationError, AnnotationSessionDir, ConnectedFillParams, ConnectedRegion, FillScope,
    LabelChunkKey, MorphologyDelta, MorphologyParams, RecoverableSession, SegmentationStore,
    TracksStore,
};
use m4d_format::Manifest;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegTool {
    Hand,
    PaintBrush,
    PaintFill,
    ExpandShrink,
    EraseBrush,
    EraseFill,
    PickLabel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackTool {
    Hand,
    Place,
    Edit,
    Erase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SegJobStatus {
    Fill {
        visited_voxels: usize,
    },
    Morph {
        label: &'static str,
        done_chunks: usize,
        total_chunks: usize,
    },
}

pub(crate) struct PendingFillJob {
    pub params: ConnectedFillParams,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<AtomicUsize>,
    pub rx: mpsc::Receiver<Result<ConnectedRegion, AnnotationError>>,
    pub worker: Option<std::thread::JoinHandle<()>>,
}

pub(crate) struct PendingMorphJob {
    pub params: MorphologyParams,
    pub summary_label: &'static str,
    pub expand_shrink_delta: Option<i32>,
    pub total_chunks: usize,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<AtomicUsize>,
    pub rx: mpsc::Receiver<Result<MorphologyDelta, AnnotationError>>,
    pub worker: Option<std::thread::JoinHandle<()>>,
}

pub(crate) enum PendingSegJob {
    Fill(PendingFillJob),
    Morph(PendingMorphJob),
}

pub struct ParkedAnnotations {
    pub(crate) session_dir: Option<AnnotationSessionDir>,
    pub(crate) recoverable: Vec<RecoverableSession>,
    pub(crate) seg_dirty_channels: HashSet<u32>,
    pub(crate) tracks_dirty_channels: HashSet<u32>,
    pub(crate) active_seg_channel: Option<u32>,
    pub(crate) active_label_id: u16,
    pub(crate) active_track_channel: Option<u32>,
    pub(crate) active_track_id: Option<u32>,
    pub(crate) seg_tool: SegTool,
    pub(crate) track_tool: TrackTool,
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
}

impl ParkedAnnotations {
    pub fn has_unsaved_seg(&self) -> bool {
        !self.seg_dirty_channels.is_empty()
    }

    pub fn has_unsaved_tracks(&self) -> bool {
        !self.tracks_dirty_channels.is_empty()
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.has_unsaved_seg() || self.has_unsaved_tracks()
    }

    pub fn close_clean(&mut self) {
        if let Some(dir) = self.session_dir.as_mut() {
            dir.mark_clean_close();
        }
        self.session_dir = None;
    }
}

pub struct AnnotationBridge {
    package_dir: PathBuf,
    pub(crate) manifest: Manifest,
    recoverable: Vec<RecoverableSession>,
    pub(crate) seg: Option<SegmentationStore>,
    pub(crate) tracks: Option<TracksStore>,
    pub active_seg_channel: Option<u32>,
    pub active_label_id: u16,
    pub active_track_channel: Option<u32>,
    pub active_track_id: Option<u32>,
    pub hovered_track_id: Option<u32>,
    pub drag_track_override: Option<(u32, u32, DVec3)>,
    pub seg_tool: SegTool,
    pub track_tool: TrackTool,
    pub brush_3d: bool,
    pub brush_radius: f64,
    pub brush_physical: bool,
    pub brush_overwrite_others: bool,
    pub erase_any_label: bool,
    pub fill_source_channel: Option<usize>,
    pub fill_tolerance_pct: f32,
    pub fill_absolute_mode: bool,
    pub fill_abs_low_pct: f32,
    pub fill_abs_high_pct: f32,
    pub fill_invert: bool,
    pub fill_max_radius_enabled: bool,
    pub fill_max_radius: u32,
    pub fill_overwrite_others: bool,
    pub fill_scope: FillScope,
    pub expand_shrink_voxels: i32,
    pub expand_shrink_overwrite_others: bool,
    pub morph_radius: f64,
    pub morph_physical: bool,
    pub last_op_summary: Option<String>,
    pub(crate) active_stroke: Option<ActiveSegStroke>,
    pub(crate) pending_job: Option<PendingSegJob>,
    pub(crate) dirty_chunks: Vec<LabelChunkKey>,
    pub(crate) palette_dirty: bool,
    pub(crate) full_sync_needed: bool,
    pub(crate) last_synced_t: Option<u32>,
    pub(crate) last_synced_ch: Option<u32>,
    pub(crate) synced_label_lods: Option<(Option<u32>, Option<u32>)>,
    pub(crate) last_desired_label_lods: Option<(Option<u32>, Option<u32>)>,
    pub(crate) last_label_atlas_gen: Option<u64>,
    pub(crate) cached_ch_visible: bool,
    pub(crate) cached_visible_labels: HashSet<u16>,
    pub(crate) cached_label_names: HashMap<u16, String>,
    pub(crate) cached_label_colors: HashMap<u16, [f32; 3]>,
    pub(crate) last_seg_save_path: Option<PathBuf>,
    pub(crate) last_tracks_save_path: Option<PathBuf>,
    init_error: Option<String>,
    session_dir: Option<AnnotationSessionDir>,
    pub(crate) wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl AnnotationBridge {
    pub fn for_manifest(package_dir: PathBuf, manifest: Manifest) -> Self {
        let recoverable = AnnotationSessionDir::find_recoverable(None, manifest.package_identifier);
        let mut bridge = Self {
            package_dir,
            manifest,
            session_dir: None,
            recoverable,
            seg: None,
            tracks: None,
            active_seg_channel: None,
            active_label_id: 1,
            active_track_channel: None,
            active_track_id: None,
            hovered_track_id: None,
            drag_track_override: None,
            seg_tool: SegTool::Hand,
            track_tool: TrackTool::Hand,
            brush_3d: false,
            brush_radius: 8.0,
            brush_physical: false,
            brush_overwrite_others: false,
            erase_any_label: true,
            fill_source_channel: None,
            fill_tolerance_pct: 50.0,
            fill_absolute_mode: false,
            fill_abs_low_pct: 0.0,
            fill_abs_high_pct: 100.0,
            fill_invert: false,
            fill_max_radius_enabled: false,
            fill_max_radius: 20,
            fill_overwrite_others: false,
            fill_scope: FillScope::Volume3D,
            expand_shrink_voxels: 1,
            expand_shrink_overwrite_others: false,
            morph_radius: 2.0,
            morph_physical: false,
            last_seg_save_path: None,
            last_tracks_save_path: None,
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
            init_error: None,
            wakeup: None,
        };
        if bridge.recoverable.is_empty()
            && let Err(err) = bridge.start_fresh()
        {
            bridge.init_error = Some(err.to_string());
        }
        bridge
    }

    pub fn init_error(&self) -> Option<&str> {
        self.init_error.as_deref()
    }

    pub fn take_init_error(&mut self) -> Option<String> {
        self.init_error.take()
    }

    pub fn recoverable_sessions(&self) -> &[RecoverableSession] {
        &self.recoverable
    }

    pub fn start_fresh(&mut self) -> Result<(), AnnotationError> {
        let dir = AnnotationSessionDir::create_new(
            None,
            self.manifest.package_identifier,
            &self.manifest.dataset_name,
        )?;
        self.open_stores(dir, true)?;
        Ok(())
    }

    pub fn recover_session(&mut self, index: usize) -> Result<(), AnnotationError> {
        let Some(rec) = self.recoverable.get(index).cloned() else {
            return Err(AnnotationError::InvalidInput(
                "recoverable session index out of range".into(),
            ));
        };
        let dir = AnnotationSessionDir::recover(&rec)?;
        self.open_stores(dir, false)?;
        self.recoverable.clear();
        Ok(())
    }

    pub fn discard_recoverable_and_start_fresh(&mut self) -> Result<(), AnnotationError> {
        let mut remaining = Vec::new();
        let mut first_err: Option<AnnotationError> = None;
        for r in self.recoverable.drain(..) {
            match AnnotationSessionDir::discard(&r) {
                Ok(()) | Err(AnnotationError::SessionLocked) => {}
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                    remaining.push(r);
                }
            }
        }
        self.recoverable = remaining;
        if let Some(err) = first_err {
            return Err(err);
        }
        match self.start_fresh() {
            Ok(()) => Ok(()),
            Err(err) => {
                self.init_error = Some(err.to_string());
                Err(err)
            }
        }
    }

    fn open_stores(
        &mut self,
        mut dir: AnnotationSessionDir,
        load_packaged: bool,
    ) -> Result<(), AnnotationError> {
        struct OpenedStores {
            seg: SegmentationStore,
            tracks: TracksStore,
            active_seg_channel: Option<u32>,
            active_label_id: Option<u16>,
            active_track_channel: Option<u32>,
            active_track_id: Option<u32>,
            packaged_errors: Vec<String>,
        }
        let opened = (|| -> Result<OpenedStores, AnnotationError> {
            let mut seg = SegmentationStore::open(
                &dir.segmentation_db_path(),
                self.manifest.dimensions_xyz,
                self.manifest.levels.clone(),
            )?;
            let mut packaged_errors = Vec::new();
            if load_packaged && !self.manifest.packaged_segmentations.is_empty() {
                match std::fs::canonicalize(&self.package_dir) {
                    Ok(canon_pkg) => {
                        for pseg in &self.manifest.packaged_segmentations {
                            if let Err(err) =
                                m4d_format::validate_packaged_segmentation_path(&pseg.relative_path)
                            {
                                packaged_errors
                                    .push(format!("packaged segmentation '{}': {err}", pseg.label));
                                continue;
                            }
                            let raw_path = self.package_dir.join(&pseg.relative_path);
                            let canon_db = match std::fs::canonicalize(&raw_path) {
                                Ok(p) => p,
                                Err(err) => {
                                    packaged_errors.push(format!(
                                        "packaged segmentation '{}' ({}): {err}",
                                        pseg.label, pseg.relative_path
                                    ));
                                    continue;
                                }
                            };
                            if !canon_db.starts_with(&canon_pkg) || !canon_db.is_file() {
                                packaged_errors.push(format!(
                                    "packaged segmentation '{}' escapes package directory",
                                    pseg.label
                                ));
                                continue;
                            }
                            if let Err(err) = seg.import_sqlite(&canon_db, Some(&pseg.label), true)
                            {
                                packaged_errors
                                    .push(format!("packaged segmentation '{}': {err}", pseg.label));
                            }
                        }
                    }
                    Err(err) => {
                        packaged_errors.push(format!("failed to resolve package directory: {err}"));
                    }
                }
            }
            let mut tracks = TracksStore::open(&dir.tracks_db_path())?;
            let seg_channels = seg.list_channels()?;
            let track_channels = tracks.list_channels()?;
            if !load_packaged {
                let seg_dirty: HashSet<u32> = seg_channels
                    .iter()
                    .filter(|c| !c.read_only)
                    .map(|c| c.id)
                    .collect();
                seg.set_dirty_channels(seg_dirty);
                let track_dirty: HashSet<u32> = track_channels.iter().map(|c| c.id).collect();
                tracks.set_dirty_channels(track_dirty);
            }
            let active_seg_channel = seg_channels.first().map(|c| c.id);
            let active_label_id = if let Some(ch) = active_seg_channel {
                seg.list_labels(ch)?.first().map(|l| l.label_id)
            } else {
                None
            };
            let active_track_channel = track_channels.first().map(|c| c.id);
            let active_track_id = if let Some(ch) = active_track_channel {
                tracks.list_tracks(ch)?.first().map(|t| t.id)
            } else {
                None
            };
            Ok(OpenedStores {
                seg,
                tracks,
                active_seg_channel,
                active_label_id,
                active_track_channel,
                active_track_id,
                packaged_errors,
            })
        })();

        let opened = match opened {
            Ok(v) => v,
            Err(err) => {
                if load_packaged {
                    dir.mark_clean_close();
                }
                return Err(err);
            }
        };

        let had_unsaved = self.has_unsaved_changes();
        self.cancel_pending_seg_job_and_wait();
        self.active_stroke = None;
        self.seg = None;
        self.tracks = None;
        if let Some(mut old_dir) = self.session_dir.take()
            && !had_unsaved
        {
            old_dir.mark_clean_close();
        }

        self.active_seg_channel = opened.active_seg_channel;
        if let Some(lbl) = opened.active_label_id {
            self.active_label_id = lbl;
        }
        self.active_track_channel = opened.active_track_channel;
        self.active_track_id = opened.active_track_id;
        self.hovered_track_id = None;
        self.drag_track_override = None;
        self.last_op_summary = None;
        self.dirty_chunks.clear();
        self.last_synced_t = None;
        self.last_synced_ch = None;
        self.synced_label_lods = None;
        self.last_desired_label_lods = None;
        self.last_label_atlas_gen = None;
        self.cached_ch_visible = false;
        self.cached_visible_labels.clear();
        self.cached_label_names.clear();
        self.cached_label_colors.clear();
        self.seg = Some(opened.seg);
        self.tracks = Some(opened.tracks);
        self.session_dir = Some(dir);
        self.init_error = if opened.packaged_errors.is_empty() {
            None
        } else {
            Some(opened.packaged_errors.join("; "))
        };
        self.palette_dirty = true;
        self.full_sync_needed = true;
        Ok(())
    }

    pub fn mark_clean_close(&mut self) {
        self.cancel_pending_seg_job_and_wait();
        self.seg = None;
        self.tracks = None;
        if let Some(dir) = self.session_dir.as_mut() {
            dir.mark_clean_close();
        }
        self.session_dir = None;
    }

    pub fn set_package_dir(&mut self, package_dir: PathBuf) {
        self.package_dir = package_dir;
    }

    pub fn has_unsaved_seg(&self) -> bool {
        self.seg.as_ref().is_some_and(SegmentationStore::any_dirty)
    }

    pub fn has_unsaved_tracks(&self) -> bool {
        self.tracks.as_ref().is_some_and(TracksStore::any_dirty)
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.has_unsaved_seg() || self.has_unsaved_tracks()
    }

    pub fn has_undo_or_redo(&self) -> bool {
        self.seg
            .as_ref()
            .is_some_and(SegmentationStore::has_undo_or_redo)
            || self
                .tracks
                .as_ref()
                .is_some_and(TracksStore::has_undo_or_redo)
    }

    pub fn park(mut self) -> ParkedAnnotations {
        let _ = self.finish_seg_stroke(false);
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
        self.seg = None;
        self.tracks = None;
        ParkedAnnotations {
            session_dir: self.session_dir.take(),
            recoverable: std::mem::take(&mut self.recoverable),
            seg_dirty_channels,
            tracks_dirty_channels,
            active_seg_channel: self.active_seg_channel,
            active_label_id: self.active_label_id,
            active_track_channel: self.active_track_channel,
            active_track_id: self.active_track_id,
            seg_tool: self.seg_tool,
            track_tool: self.track_tool,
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
        }
    }

    pub fn resume(
        package_dir: PathBuf,
        manifest: Manifest,
        mut parked: ParkedAnnotations,
    ) -> Result<Self, (Box<ParkedAnnotations>, AnnotationError)> {
        let mut opened_seg = None;
        let mut opened_tracks = None;
        let mut opened_dir = None;
        let mut active_seg_channel = parked.active_seg_channel;
        let mut active_label_id = parked.active_label_id;
        let mut active_track_channel = parked.active_track_channel;
        let mut active_track_id = parked.active_track_id;

        if let Some(dir) = parked.session_dir.take() {
            let opened = (|| -> Result<(SegmentationStore, TracksStore), AnnotationError> {
                let mut seg = SegmentationStore::open(
                    &dir.segmentation_db_path(),
                    manifest.dimensions_xyz,
                    manifest.levels.clone(),
                )?;
                let mut tracks = TracksStore::open(&dir.tracks_db_path())?;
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
                Ok((seg, tracks))
            })();
            match opened {
                Ok((seg, tracks)) => {
                    opened_seg = Some(seg);
                    opened_tracks = Some(tracks);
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
            active_seg_channel,
            active_label_id,
            active_track_channel,
            active_track_id,
            hovered_track_id: None,
            drag_track_override: None,
            seg_tool: parked.seg_tool,
            track_tool: parked.track_tool,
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

    pub fn seg(&self) -> Option<&SegmentationStore> {
        self.seg.as_ref()
    }

    pub fn seg_mut(&mut self) -> Option<&mut SegmentationStore> {
        self.seg.as_mut()
    }

    pub fn tracks(&self) -> Option<&TracksStore> {
        self.tracks.as_ref()
    }

    pub fn tracks_mut(&mut self) -> Option<&mut TracksStore> {
        self.tracks.as_mut()
    }

    pub fn has_active_seg_stroke(&self) -> bool {
        self.active_stroke.is_some()
    }

    pub fn last_seg_save_path(&self) -> Option<&std::path::Path> {
        self.last_seg_save_path.as_deref()
    }

    pub fn last_tracks_save_path(&self) -> Option<&std::path::Path> {
        self.last_tracks_save_path.as_deref()
    }
}

impl Drop for AnnotationBridge {
    fn drop(&mut self) {
        self.cancel_pending_seg_job_and_wait();
    }
}
