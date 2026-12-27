use crate::annotations::AnnotationBridge;
use crate::state::PanelKind;
use m4d_annotations::{AnnotationError, LabelInfo, SegmentationChannel, TrackChannel};
use std::path::Path;

impl AnnotationBridge {
    pub(crate) fn is_active_label_valid(&self, ch_id: u32) -> bool {
        if self.active_label_id == 0 {
            return false;
        }
        self.seg
            .as_ref()
            .and_then(|s| s.list_labels(ch_id).ok())
            .is_some_and(|list| list.iter().any(|l| l.label_id == self.active_label_id))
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
        if self
            .active_stroke
            .as_ref()
            .is_some_and(|s| s.params.channel_id != ch_id)
        {
            let _ = self.finish_seg_stroke(false);
        }
        self.active_seg_channel = Some(ch_id);
        if let Some(seg) = self.seg.as_ref()
            && let Ok(labels) = seg.list_labels(ch_id)
            && !labels.iter().any(|l| l.label_id == self.active_label_id)
        {
            self.active_label_id = labels.first().map_or(0, |l| l.label_id);
        }
        self.palette_dirty = true;
        self.full_sync_needed = true;
    }

    pub fn select_track_channel(&mut self, ch_id: u32) {
        self.active_track_channel = Some(ch_id);
        self.hovered_track_id = None;
        self.drag_track_override = None;
        if let Some(tracks) = self.tracks.as_ref()
            && let Ok(list) = tracks.list_tracks(ch_id)
        {
            let keep = self
                .active_track_id
                .is_some_and(|tid| list.iter().any(|t| t.id == tid));
            if !keep {
                self.active_track_id = list.first().map(|t| t.id);
            }
        } else {
            self.active_track_id = None;
        }
    }

    pub fn create_track_channel(&mut self, name: &str) -> Result<TrackChannel, AnnotationError> {
        let tracks = self
            .tracks
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let ch = tracks.create_channel(name)?;
        self.select_track_channel(ch.id);
        Ok(ch)
    }

    pub fn create_seg_channel(
        &mut self,
        name: &str,
    ) -> Result<SegmentationChannel, AnnotationError> {
        let _ = self.finish_seg_stroke(false);
        let seg = self
            .seg_write()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let ch = seg.create_channel(name)?;
        let lbl = seg.allocate_label(ch.id, Some("Label 1"))?;
        self.active_seg_channel = Some(ch.id);
        self.active_label_id = lbl.label_id;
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
            .seg_write()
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
            .seg_write()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let loaded = seg.import_sqlite(path, None, false)?;
        self.last_seg_save_path = Some(path.to_path_buf());
        if let Some(first) = loaded.first() {
            self.select_seg_channel(first.id);
        }
        Ok(loaded)
    }

    pub fn delete_seg_channel(&mut self, ch_id: u32) -> Result<(), AnnotationError> {
        self.cancel_pending_seg_job_and_wait();
        if self
            .active_stroke
            .as_ref()
            .is_some_and(|s| s.params.channel_id == ch_id)
        {
            self.active_stroke = None;
        }
        let active_ch = self.active_seg_channel;
        let seg = self
            .seg_write()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        seg.delete_channel(ch_id)?;
        let next_active = if active_ch == Some(ch_id) {
            let remaining = seg.list_channels()?;
            let next_ch = remaining.first().map(|c| c.id);
            let next_lbl = match next_ch {
                Some(nc) => seg.list_labels(nc)?.first().map_or(0, |l| l.label_id),
                None => 0,
            };
            Some((next_ch, next_lbl))
        } else {
            None
        };
        if let Some((next_ch, next_lbl)) = next_active {
            self.active_seg_channel = next_ch;
            self.active_label_id = next_lbl;
        }
        self.palette_dirty = true;
        self.full_sync_needed = true;
        Ok(())
    }

    pub fn set_label_visibility(
        &mut self,
        ch_id: u32,
        label_id: u16,
        visible: bool,
    ) -> Result<(), AnnotationError> {
        let seg = self
            .seg_write()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        seg.set_label_visibility(ch_id, label_id, visible)?;
        self.palette_dirty = true;
        Ok(())
    }

    pub fn allocate_label(&mut self, name: Option<&str>) -> Result<LabelInfo, AnnotationError> {
        let ch = self
            .active_seg_channel
            .ok_or_else(|| AnnotationError::InvalidInput("no active seg channel".into()))?;
        let seg = self
            .seg_write()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        let info = seg.allocate_label(ch, name)?;
        self.active_label_id = info.label_id;
        self.palette_dirty = true;
        Ok(info)
    }

    pub fn update_label(&mut self, info: &LabelInfo) -> Result<(), AnnotationError> {
        let seg = self
            .seg_write()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        seg.upsert_label(info)?;
        self.palette_dirty = true;
        Ok(())
    }

    pub fn delete_label(&mut self, label_id: u16) -> Result<(), AnnotationError> {
        self.cancel_pending_seg_job_and_wait();
        let Some(ch) = self.active_seg_channel else {
            return Ok(());
        };
        if self
            .active_stroke
            .as_ref()
            .is_some_and(|s| s.params.channel_id == ch)
        {
            self.active_stroke = None;
            self.full_sync_needed = true;
        }
        let tp_count = self.manifest.timepoint_count;
        let cur_lbl = self.active_label_id;
        let Some(seg) = self.seg_write() else {
            return Ok(());
        };
        let dirty = seg.delete_label(ch, label_id, tp_count)?;
        let next_lbl = if cur_lbl == label_id {
            Some(seg.list_labels(ch)?.first().map_or(0, |l| l.label_id))
        } else {
            None
        };
        self.dirty_chunks.extend(dirty);
        if let Some(nl) = next_lbl {
            self.active_label_id = nl;
        }
        self.palette_dirty = true;
        Ok(())
    }

    pub fn clear_label_at_t(&mut self, label_id: u16, t: u32) -> Result<bool, AnnotationError> {
        self.cancel_pending_seg_job_and_wait();
        let Some(ch) = self.active_seg_channel else {
            return Ok(false);
        };
        if self
            .active_stroke
            .as_ref()
            .is_some_and(|s| s.params.channel_id == ch && s.params.t == t)
        {
            self.active_stroke = None;
            self.full_sync_needed = true;
        }
        let Some(seg) = self.seg_write() else {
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
        self.clear_all_labels_for_channel(ch)
    }

    pub fn clear_all_labels_for_channel(&mut self, ch: u32) -> Result<(), AnnotationError> {
        self.cancel_pending_seg_job_and_wait();
        if self
            .active_stroke
            .as_ref()
            .is_some_and(|s| s.params.channel_id == ch)
        {
            self.active_stroke = None;
        }
        let Some(seg) = self.seg_write() else {
            return Ok(());
        };
        seg.clear_all_labels(ch)?;
        if self.active_seg_channel == Some(ch) {
            self.active_label_id = 0;
        }
        self.palette_dirty = true;
        self.full_sync_needed = true;
        Ok(())
    }

    pub fn reorder_label(&mut self, label_id: u16, delta: i32) -> Result<(), AnnotationError> {
        let Some(ch) = self.active_seg_channel else {
            return Ok(());
        };
        let Some(seg) = self.seg_write() else {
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
            .seg_write()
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
            if let Some(l0) = seg.peek_cached_voxel_at_lod(ch, t, 0, full_xyz) {
                l0
            } else if let Some((lod_2d, lod_3d)) = self.synced_label_lods {
                let mut lods = [lod_2d, lod_3d];
                if let (Some(a), Some(b)) = (lods[0], lods[1])
                    && b < a
                {
                    lods.swap(0, 1);
                }
                let mut found = 0u16;
                for lod in lods.into_iter().flatten() {
                    if lod > 0
                        && let Some(v) = seg.peek_cached_voxel_at_lod(ch, t, lod, full_xyz)
                    {
                        found = v;
                        break;
                    }
                }
                found
            } else {
                0
            }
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
