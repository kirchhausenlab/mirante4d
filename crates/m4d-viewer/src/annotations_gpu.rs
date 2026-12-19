use crate::annotations::AnnotationBridge;
use crate::track_geom::{
    TrackOverlay2D, build_track_geometry_3d, build_track_overlay_2d, pick_track_2d, pick_track_3d,
};
use m4d_annotations::{
    AnnotationError, LabelChunkKey, SegmentationChannel, TrackChannel, TrackRecord,
    export_tracks_csv, import_tracks_csv,
};
use m4d_format::BrickKey;
use m4d_render::{
    CameraView, GpuContext, OverlayLine, SlicePlane, TrackSphereInstance, VolumeRenderer,
};
use std::path::Path;

impl AnnotationBridge {
    pub fn load_tracks_sqlite(
        &mut self,
        path: &Path,
    ) -> Result<Vec<TrackChannel>, AnnotationError> {
        let tracks = self
            .tracks
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let loaded = tracks.import_sqlite(path)?;
        self.last_tracks_save_path = Some(path.to_path_buf());
        if let Some(first) = loaded.first() {
            self.select_track_channel(first.id);
        }
        Ok(loaded)
    }

    pub fn import_tracks_csv(&mut self, path: &Path, name: &str) -> Result<usize, AnnotationError> {
        let tracks = self
            .tracks
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let (ch, count) = import_tracks_csv(tracks, path, name)?;
        self.select_track_channel(ch.id);
        Ok(count)
    }

    pub fn export_tracks_csv(&self, dest: &Path) -> Result<usize, AnnotationError> {
        let ch = self
            .active_track_channel
            .ok_or_else(|| AnnotationError::InvalidInput("no active track channel".into()))?;
        self.export_tracks_csv_for_channel(ch, dest)
    }

    pub fn export_tracks_csv_for_channel(
        &self,
        channel_id: u32,
        dest: &Path,
    ) -> Result<usize, AnnotationError> {
        let tracks = self
            .tracks
            .as_ref()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        export_tracks_csv(tracks, channel_id, dest)
    }

    pub fn save_tracks_sqlite(&mut self, dest: &Path) -> Result<(), AnnotationError> {
        let tracks = self
            .tracks
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        tracks.save_atomic(dest)?;
        tracks.mark_all_clean();
        self.last_tracks_save_path = Some(dest.to_path_buf());
        Ok(())
    }

    pub fn delete_track_channel(&mut self, ch_id: u32) -> Result<(), AnnotationError> {
        let tracks = self
            .tracks
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        tracks.delete_channel(ch_id)?;
        if self.active_track_channel == Some(ch_id) {
            let rem = tracks.list_channels()?;
            self.active_track_channel = rem.first().map(|c| c.id);
            self.active_track_id = self
                .active_track_channel
                .and_then(|c| tracks.list_tracks(c).ok())
                .and_then(|v| v.first().map(|t| t.id));
        }
        self.hovered_track_id = None;
        self.drag_track_override = None;
        Ok(())
    }

    pub fn active_label_lods(&self) -> Option<(Option<u32>, Option<u32>)> {
        if self.cached_ch_visible && self.active_seg_channel.is_some() {
            self.synced_label_lods
        } else {
            None
        }
    }

    pub fn sync_labels_to_gpu(
        &mut self,
        gpu: &GpuContext,
        renderer: &mut VolumeRenderer,
        t: u32,
        desired_2d_lod: Option<u32>,
        desired_3d_lod: Option<u32>,
    ) -> bool {
        let (Some(seg), Some(ch_id)) = (self.seg.as_mut(), self.active_seg_channel) else {
            let atlas = renderer.label_atlas_mut();
            let changed = atlas.is_enabled()
                || atlas.label_lod_2d().is_some()
                || atlas.label_lod_3d().is_some();
            self.cached_ch_visible = false;
            self.synced_label_lods = None;
            atlas.set_display(false, 0, 0.0);
            atlas.set_display_lods(None, None);
            return changed;
        };

        let ch_info = seg
            .list_channels()
            .ok()
            .and_then(|list| list.into_iter().find(|c| c.id == ch_id));
        let (visible, opacity) = ch_info.map_or((false, 0.55), |c| (c.visible, c.opacity));
        let clamped_opacity = opacity.clamp(0.0, 1.0);
        let mut updated = {
            let atlas = renderer.label_atlas();
            atlas.is_enabled() != visible
                || atlas.active_channel() != ch_id
                || (atlas.active_opacity() - clamped_opacity).abs() > 1e-6
        };
        self.cached_ch_visible = visible;
        renderer
            .label_atlas_mut()
            .set_display(visible, ch_id, clamped_opacity);

        let atlas_gen = renderer.label_atlas().generation();
        if self.last_label_atlas_gen != Some(atlas_gen) {
            self.full_sync_needed = true;
        }

        if self.palette_dirty {
            if let Ok(labels) = seg.list_labels(ch_id) {
                self.cached_visible_labels.clear();
                self.cached_label_names.clear();
                self.cached_label_colors.clear();
                let entries: Vec<(u16, [f32; 3], bool)> = labels
                    .iter()
                    .map(|l| {
                        if l.visible {
                            self.cached_visible_labels.insert(l.label_id);
                        }
                        self.cached_label_names.insert(l.label_id, l.name.clone());
                        self.cached_label_colors.insert(l.label_id, l.color_srgb);
                        (l.label_id, l.color_srgb, l.visible)
                    })
                    .collect();
                renderer.label_atlas().update_palette(gpu, &entries);
            }
            self.palette_dirty = false;
            updated = true;
        }

        let max_lod = self.manifest.levels.len().saturating_sub(1) as u32;
        let desired_pair = (
            desired_2d_lod.map(|l| l.min(max_lod)),
            desired_3d_lod.map(|l| l.min(max_lod)),
        );
        let has_stroke_pending = self
            .active_stroke
            .as_ref()
            .is_some_and(|s| !s.pending_gpu.is_empty());

        if self.last_synced_t != Some(t) || self.last_synced_ch != Some(ch_id) {
            self.full_sync_needed = true;
        }

        let need_resolve = self.full_sync_needed
            || self.synced_label_lods.is_none()
            || self.last_desired_label_lods != Some(desired_pair)
            || !self.dirty_chunks.is_empty()
            || has_stroke_pending;

        if need_resolve {
            let mut counts = vec![0usize; (max_lod as usize) + 1];
            if let Ok(rows) = seg.count_occupied_chunks_by_lod(ch_id, t) {
                for (lod, cnt) in rows {
                    if let Some(slot) = counts.get_mut(lod as usize) {
                        *slot = cnt;
                    }
                }
            }
            if let Some(stroke) = self.active_stroke.as_ref() {
                for key in stroke.touched_l0.keys().chain(stroke.coarse_preview.keys()) {
                    if key.t == t
                        && key.channel == ch_id
                        && let Some(slot) = counts.get_mut(key.lod as usize)
                    {
                        *slot = slot.saturating_add(1);
                    }
                }
            }
            let atlas_cap = renderer.label_atlas().capacity().max(1);
            let resolved = resolve_uniform_label_lods(
                &counts,
                max_lod,
                atlas_cap,
                desired_pair.0,
                desired_pair.1,
            );
            if self.synced_label_lods != Some(resolved) {
                self.full_sync_needed = true;
            }
            self.synced_label_lods = Some(resolved);
            self.last_desired_label_lods = Some(desired_pair);
        }

        let (lod_2d, lod_3d) = self.synced_label_lods.unwrap_or(desired_pair);
        if renderer.label_atlas().label_lod_2d() != lod_2d
            || renderer.label_atlas().label_lod_3d() != lod_3d
        {
            updated = true;
        }
        renderer.label_atlas_mut().set_display_lods(lod_2d, lod_3d);

        let mut active_lods = Vec::with_capacity(2);
        if let Some(l2) = lod_2d {
            active_lods.push(l2);
        }
        if let Some(l3) = lod_3d
            && !active_lods.contains(&l3)
        {
            active_lods.push(l3);
        }

        if self.full_sync_needed {
            renderer.label_atlas_mut().clear(gpu);
            for &lod in &active_lods {
                if let Ok(keys) = seg.list_occupied_chunks_at_lod(ch_id, t, lod) {
                    for key in keys {
                        if let Ok(vox) = seg.read_chunk(key) {
                            let _ = renderer.label_atlas_mut().upload_chunk(
                                gpu,
                                to_brick_key(key),
                                &vox,
                            );
                        }
                    }
                }
            }
            if let Some(stroke) = self.active_stroke.as_mut() {
                if active_lods.contains(&0) {
                    for (key, vox) in &stroke.touched_l0 {
                        if key.t == t && key.channel == ch_id {
                            let _ = renderer.label_atlas_mut().upload_chunk(
                                gpu,
                                to_brick_key(*key),
                                vox,
                            );
                        }
                    }
                }
                for (key, vox) in &stroke.coarse_preview {
                    if key.t == t && key.channel == ch_id && active_lods.contains(&key.lod) {
                        let _ =
                            renderer
                                .label_atlas_mut()
                                .upload_chunk(gpu, to_brick_key(*key), vox);
                    }
                }
                stroke.pending_gpu.clear();
            }
            renderer.label_atlas_mut().rebuild_page_table(gpu, t, ch_id);
            self.dirty_chunks.clear();
            self.full_sync_needed = false;
            self.last_synced_t = Some(t);
            self.last_synced_ch = Some(ch_id);
            updated = true;
        } else if !self.dirty_chunks.is_empty() {
            let mut uploaded_any = false;
            let dirty = std::mem::take(&mut self.dirty_chunks);
            for key in dirty {
                if key.t == t
                    && key.channel == ch_id
                    && active_lods.contains(&key.lod)
                    && let Ok(vox) = seg.read_chunk(key)
                {
                    let _ = renderer
                        .label_atlas_mut()
                        .upload_chunk(gpu, to_brick_key(key), &vox);
                    uploaded_any = true;
                }
            }
            if uploaded_any {
                renderer.label_atlas_mut().rebuild_page_table(gpu, t, ch_id);
                updated = true;
            }
        }

        if let Some(stroke) = self.active_stroke.as_mut()
            && !stroke.pending_gpu.is_empty()
        {
            let mut uploaded_any = false;
            let pending: Vec<(LabelChunkKey, Vec<u16>)> = stroke.pending_gpu.drain().collect();
            for (key, vox) in pending {
                if key.t == t && key.channel == ch_id && active_lods.contains(&key.lod) {
                    let _ = renderer
                        .label_atlas_mut()
                        .upload_chunk(gpu, to_brick_key(key), &vox);
                    uploaded_any = true;
                }
            }
            if uploaded_any {
                renderer.label_atlas_mut().rebuild_page_table(gpu, t, ch_id);
                updated = true;
            }
        }

        self.last_label_atlas_gen = Some(renderer.label_atlas().generation());
        updated
    }

    pub fn build_track_geometry(
        &self,
        current_t: u32,
        pulse_phase_secs: f32,
    ) -> (Vec<OverlayLine>, Vec<TrackSphereInstance>) {
        let Some(tracks) = self.tracks.as_ref() else {
            return (Vec::new(), Vec::new());
        };
        build_track_geometry_3d(
            tracks,
            current_t,
            self.active_track_id,
            pulse_phase_secs,
            self.drag_track_override,
        )
    }

    pub fn build_2d_track_overlay(
        &self,
        plane: &SlicePlane,
        current_t: u32,
        pulse_phase_secs: f32,
    ) -> Vec<TrackOverlay2D> {
        let Some(tracks) = self.tracks.as_ref() else {
            return Vec::new();
        };
        build_track_overlay_2d(
            tracks,
            plane,
            current_t,
            self.active_track_id,
            pulse_phase_secs,
            self.drag_track_override,
        )
    }

    pub fn pick_track_2d(
        &self,
        plane: &SlicePlane,
        px: f64,
        py: f64,
        current_t: u32,
    ) -> Option<(u32, u32)> {
        let tracks = self.tracks.as_ref()?;
        pick_track_2d(tracks, plane, px, py, current_t)
    }

    pub fn pick_track_3d(
        &self,
        view: &CameraView,
        px: f64,
        py: f64,
        current_t: u32,
    ) -> Option<(u32, u32)> {
        let tracks = self.tracks.as_ref()?;
        pick_track_3d(tracks, view, px, py, current_t)
    }

    pub fn track_channels(&self) -> Vec<TrackChannel> {
        self.tracks
            .as_ref()
            .and_then(|t| t.list_channels().ok())
            .unwrap_or_default()
    }

    pub fn seg_channels(&self) -> Vec<SegmentationChannel> {
        self.seg
            .as_ref()
            .and_then(|s| s.list_channels().ok())
            .unwrap_or_default()
    }

    pub fn track_record(&self, track_id: u32) -> Option<TrackRecord> {
        self.tracks.as_ref()?.get_track(track_id).ok().flatten()
    }
}

fn resolve_uniform_label_lods(
    counts: &[usize],
    max_lod: u32,
    atlas_cap: usize,
    desired_2d: Option<u32>,
    desired_3d: Option<u32>,
) -> (Option<u32>, Option<u32>) {
    match (desired_2d, desired_3d) {
        (None, None) => (None, None),
        (Some(d2), None) => {
            let mut l2 = d2.min(max_lod);
            while l2 < max_lod && counts.get(l2 as usize).copied().unwrap_or(0) > atlas_cap {
                l2 += 1;
            }
            (Some(l2), None)
        }
        (None, Some(d3)) => {
            let mut l3 = d3.min(max_lod);
            while l3 < max_lod && counts.get(l3 as usize).copied().unwrap_or(0) > atlas_cap {
                l3 += 1;
            }
            (None, Some(l3))
        }
        (Some(d2), Some(d3)) => {
            let mut l2 = d2.min(max_lod);
            let mut l3 = d3.min(max_lod);
            loop {
                let c2 = counts.get(l2 as usize).copied().unwrap_or(0);
                let needed = if l2 == l3 {
                    c2
                } else {
                    c2 + counts.get(l3 as usize).copied().unwrap_or(0)
                };
                if needed <= atlas_cap {
                    return (Some(l2), Some(l3));
                }
                if l3 < max_lod {
                    l3 += 1;
                } else if l2 < l3 && c2 <= atlas_cap {
                    return (Some(l2), Some(l2));
                } else if l2 < max_lod {
                    l2 += 1;
                } else {
                    return (Some(l2), Some(l3));
                }
            }
        }
    }
}

fn to_brick_key(k: LabelChunkKey) -> BrickKey {
    BrickKey {
        t: k.t,
        c: k.channel,
        lod: k.lod,
        bx: k.bx,
        by: k.by,
        bz: k.bz,
    }
}
