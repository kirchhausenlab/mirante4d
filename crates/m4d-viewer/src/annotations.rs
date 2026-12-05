use crate::seg_stroke::ActiveSegStroke;
use crate::state::PanelKind;
use glam::DVec3;
use m4d_annotations::{
    AnnotationError, AnnotationSessionDir, ConnectedFillParams, ConnectedRegion, FillScope,
    LabelChunkKey, LabelInfo, RecoverableSession, SegmentationChannel, SegmentationStore,
    TracksStore,
};
use m4d_format::Manifest;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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

pub(crate) struct PendingFillJob {
    pub params: ConnectedFillParams,
    pub cancel: Arc<AtomicBool>,
    pub progress: Arc<AtomicUsize>,
    pub rx: mpsc::Receiver<Result<ConnectedRegion, AnnotationError>>,
    pub worker: Option<std::thread::JoinHandle<()>>,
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
}

impl ParkedAnnotations {
    pub fn has_unsaved_changes(&self) -> bool {
        !self.seg_dirty_channels.is_empty() || !self.tracks_dirty_channels.is_empty()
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
    session_dir: Option<AnnotationSessionDir>,
    recoverable: Vec<RecoverableSession>,
    pub(crate) seg: Option<SegmentationStore>,
    pub(crate) tracks: Option<TracksStore>,
    pub active_seg_channel: Option<u32>,
    pub active_label_id: u16,
    pub active_track_channel: Option<u32>,
    pub active_track_id: Option<u32>,
    pub hovered_track_id: Option<u32>,
    pub drag_track_override: Option<(u32, DVec3)>,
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
    pub(crate) pending_fill: Option<PendingFillJob>,
    pub(crate) dirty_chunks: Vec<LabelChunkKey>,
    pub(crate) palette_dirty: bool,
    pub(crate) full_sync_needed: bool,
    pub(crate) last_synced_t: Option<u32>,
    pub(crate) last_synced_ch: Option<u32>,
    pub(crate) synced_label_lods: Option<(Option<u32>, Option<u32>)>,
    pub(crate) last_desired_label_lods: Option<(Option<u32>, Option<u32>)>,
    pub(crate) cached_ch_visible: bool,
    pub(crate) cached_visible_labels: HashSet<u16>,
    pub(crate) cached_label_names: HashMap<u16, String>,
    pub(crate) cached_label_colors: HashMap<u16, [f32; 3]>,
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
            last_op_summary: None,
            active_stroke: None,
            pending_fill: None,
            dirty_chunks: Vec::new(),
            palette_dirty: true,
            full_sync_needed: true,
            last_synced_t: None,
            last_synced_ch: None,
            synced_label_lods: None,
            last_desired_label_lods: None,
            cached_ch_visible: false,
            cached_visible_labels: HashSet::new(),
            cached_label_names: HashMap::new(),
            cached_label_colors: HashMap::new(),
        };
        if bridge.recoverable.is_empty() {
            let _ = bridge.start_fresh();
        }
        bridge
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
        self.open_stores(dir, true)
    }

    pub fn recover_session(&mut self, index: usize) -> Result<(), AnnotationError> {
        let Some(rec) = self.recoverable.get(index).cloned() else {
            return self.start_fresh();
        };
        let dir = AnnotationSessionDir::recover(&rec)?;
        self.recoverable.clear();
        self.open_stores(dir, false)
    }

    pub fn discard_recoverable_and_start_fresh(&mut self) -> Result<(), AnnotationError> {
        let recs = std::mem::take(&mut self.recoverable);
        for r in &recs {
            let _ = AnnotationSessionDir::discard(r);
        }
        self.start_fresh()
    }

    fn open_stores(
        &mut self,
        dir: AnnotationSessionDir,
        load_packaged: bool,
    ) -> Result<(), AnnotationError> {
        let mut seg = SegmentationStore::open(
            &dir.segmentation_db_path(),
            self.manifest.dimensions_xyz,
            self.manifest.levels.clone(),
        )?;
        if load_packaged {
            for pseg in &self.manifest.packaged_segmentations {
                let db_path = self.package_dir.join(&pseg.relative_path);
                if db_path.exists() {
                    let _ = seg.import_sqlite(&db_path, Some(&pseg.label), true);
                }
            }
        }
        let tracks = TracksStore::open(&dir.tracks_db_path())?;
        self.active_seg_channel = seg.list_channels()?.first().map(|c| c.id);
        if let Some(ch) = self.active_seg_channel
            && let Some(first_lbl) = seg.list_labels(ch)?.first()
        {
            self.active_label_id = first_lbl.label_id;
        }
        self.active_track_channel = tracks.list_channels()?.first().map(|c| c.id);
        if let Some(ch) = self.active_track_channel {
            self.active_track_id = tracks.list_tracks(ch)?.first().map(|t| t.id);
        }
        self.seg = Some(seg);
        self.tracks = Some(tracks);
        self.session_dir = Some(dir);
        self.palette_dirty = true;
        self.full_sync_needed = true;
        Ok(())
    }

    pub fn mark_clean_close(&mut self) {
        self.cancel_pending_fill_and_wait();
        self.seg = None;
        self.tracks = None;
        if let Some(dir) = self.session_dir.as_mut() {
            dir.mark_clean_close();
        }
        self.session_dir = None;
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.seg.as_ref().is_some_and(SegmentationStore::any_dirty)
            || self.tracks.as_ref().is_some_and(TracksStore::any_dirty)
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
        self.cancel_pending_fill_and_wait();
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
            pending_fill: None,
            dirty_chunks: Vec::new(),
            palette_dirty: true,
            full_sync_needed: true,
            last_synced_t: None,
            last_synced_ch: None,
            synced_label_lods: None,
            last_desired_label_lods: None,
            cached_ch_visible: false,
            cached_visible_labels: HashSet::new(),
            cached_label_names: HashMap::new(),
            cached_label_colors: HashMap::new(),
        };
        if bridge.session_dir.is_none()
            && bridge.recoverable.is_empty()
            && let Err(err) = bridge.start_fresh()
        {
            return Err((Box::new(bridge.park()), err));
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

    pub fn is_active_seg_read_only(&self) -> bool {
        let (Some(seg), Some(ch_id)) = (self.seg.as_ref(), self.active_seg_channel) else {
            return false;
        };
        seg.list_channels()
            .ok()
            .and_then(|list| list.into_iter().find(|c| c.id == ch_id))
            .is_some_and(|c| c.read_only)
    }

    pub fn select_seg_channel(&mut self, ch_id: u32) {
        self.active_seg_channel = Some(ch_id);
        if let Some(seg) = self.seg.as_ref()
            && let Ok(labels) = seg.list_labels(ch_id)
            && !labels.iter().any(|l| l.label_id == self.active_label_id)
            && let Some(first) = labels.first()
        {
            self.active_label_id = first.label_id;
        }
        self.palette_dirty = true;
        self.full_sync_needed = true;
    }

    pub fn create_seg_channel(
        &mut self,
        name: &str,
    ) -> Result<SegmentationChannel, AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let ch = seg.create_channel(name)?;
        let lbl = seg.allocate_label(ch.id, Some("Label 1"))?;
        self.active_seg_channel = Some(ch.id);
        self.active_label_id = lbl.label_id;
        if self.seg_tool == SegTool::Hand {
            self.seg_tool = SegTool::PaintBrush;
        }
        self.palette_dirty = true;
        self.full_sync_needed = true;
        Ok(ch)
    }

    pub fn copy_seg_channel(
        &mut self,
        src_channel_id: u32,
        new_name: &str,
    ) -> Result<SegmentationChannel, AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let ch = seg.copy_channel(src_channel_id, new_name)?;
        self.select_seg_channel(ch.id);
        Ok(ch)
    }

    pub fn load_seg_sqlite(
        &mut self,
        path: &Path,
    ) -> Result<Vec<SegmentationChannel>, AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let loaded = seg.import_sqlite(path, None, false)?;
        if let Some(first) = loaded.first() {
            self.select_seg_channel(first.id);
        }
        Ok(loaded)
    }

    pub fn delete_seg_channel(&mut self, ch_id: u32) -> Result<(), AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        seg.delete_channel(ch_id)?;
        let remaining = seg.list_channels()?;
        self.active_seg_channel = remaining.first().map(|c| c.id);
        self.palette_dirty = true;
        self.full_sync_needed = true;
        Ok(())
    }

    pub fn allocate_label(&mut self, name: Option<&str>) -> Result<LabelInfo, AnnotationError> {
        let ch = self
            .active_seg_channel
            .ok_or_else(|| AnnotationError::InvalidInput("no active seg channel".into()))?;
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let info = seg.allocate_label(ch, name)?;
        self.active_label_id = info.label_id;
        self.palette_dirty = true;
        Ok(info)
    }

    pub fn update_label(&mut self, info: &LabelInfo) -> Result<(), AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        seg.upsert_label(info)?;
        self.palette_dirty = true;
        Ok(())
    }

    pub fn delete_label(&mut self, label_id: u16) -> Result<(), AnnotationError> {
        let Some(ch) = self.active_seg_channel else {
            return Ok(());
        };
        let Some(seg) = self.seg.as_mut() else {
            return Ok(());
        };
        let dirty = seg.delete_label(ch, label_id, self.manifest.timepoint_count)?;
        self.dirty_chunks.extend(dirty);
        if self.active_label_id == label_id
            && let Some(first) = seg.list_labels(ch)?.first()
        {
            self.active_label_id = first.label_id;
        }
        self.palette_dirty = true;
        Ok(())
    }

    pub fn clear_label_at_t(&mut self, label_id: u16, t: u32) -> Result<bool, AnnotationError> {
        let Some(ch) = self.active_seg_channel else {
            return Ok(false);
        };
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let dirty = seg.clear_label_at_t(ch, label_id, t)?;
        let changed = !dirty.is_empty();
        self.dirty_chunks.extend(dirty);
        Ok(changed)
    }

    pub fn clear_all_labels(&mut self) -> Result<(), AnnotationError> {
        let Some(ch) = self.active_seg_channel else {
            return Ok(());
        };
        let Some(seg) = self.seg.as_mut() else {
            return Ok(());
        };
        seg.clear_all_labels(ch)?;
        self.palette_dirty = true;
        self.full_sync_needed = true;
        Ok(())
    }

    pub fn reorder_label(&mut self, label_id: u16, delta: i32) -> Result<(), AnnotationError> {
        let Some(ch) = self.active_seg_channel else {
            return Ok(());
        };
        let Some(seg) = self.seg.as_mut() else {
            return Ok(());
        };
        seg.reorder_label(ch, label_id, delta)
    }

    pub fn pick_label_at(&mut self, t: u32, voxel: [u32; 3]) -> Result<u16, AnnotationError> {
        let Some(ch) = self.active_seg_channel else {
            return Ok(0);
        };
        let Some(seg) = self.seg.as_mut() else {
            return Ok(0);
        };
        let picked = seg.pick_label_at(ch, t, voxel)?;
        if picked != 0 {
            self.active_label_id = picked;
            self.last_op_summary = Some(format!("Picked label {picked}"));
        }
        Ok(picked)
    }

    pub fn set_seg_channel_style(
        &mut self,
        ch_id: u32,
        visible: bool,
        opacity: f32,
    ) -> Result<(), AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        seg.set_channel_visibility(ch_id, visible)?;
        seg.set_channel_opacity(ch_id, opacity)?;
        Ok(())
    }

    pub fn active_seg_stroke_panel(&self) -> Option<PanelKind> {
        self.active_stroke.as_ref().map(|s| s.panel)
    }

    pub fn sample_visible_label_cached(&self, t: u32, full_xyz: [u32; 3]) -> u16 {
        if !self.cached_ch_visible {
            return 0;
        }
        let Some(ch) = self.active_seg_channel else {
            return 0;
        };
        let raw = if let Some(stroke) = self.active_stroke.as_ref()
            && let Some(v) = stroke.peek_voxel(t, ch, full_xyz)
        {
            v
        } else if let Some(seg) = self.seg.as_ref() {
            seg.peek_cached_voxel(ch, t, full_xyz)
        } else {
            0
        };
        if raw != 0 && self.cached_visible_labels.contains(&raw) {
            raw
        } else {
            0
        }
    }

    pub fn label_display_name(&self, label_id: u16) -> String {
        self.cached_label_names
            .get(&label_id)
            .cloned()
            .unwrap_or_else(|| format!("#{label_id}"))
    }

    pub fn label_color_srgb(&self, label_id: u16) -> Option<[f32; 3]> {
        self.cached_label_colors.get(&label_id).copied()
    }
}
