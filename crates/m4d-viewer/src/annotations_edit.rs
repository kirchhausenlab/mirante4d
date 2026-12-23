use crate::annotations::AnnotationBridge;
use crate::seg_stroke::{ActiveSegStroke, choose_brush_shape};
use crate::state::PanelKind;
use glam::{DQuat, DVec3};
use m4d_annotations::{
    AnnotationError, BrushParams, BrushShape, ConnectedFillParams, FillCriterion, TiffExportLayout,
    apply_brush_stroke, connected_fill, convert_segmentation_to_tracks, erase_connected_component,
    export_labels_tiff_16bit, export_labels_tiff_range,
};
use m4d_format::PackageReader;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, Copy)]
pub struct FillSeedRequest {
    pub source_channel: u32,
    pub t: u32,
    pub voxel: [u32; 3],
    pub iso_range: Option<[f32; 2]>,
    pub seed_ray_voxel: Option<([f64; 3], [f64; 3])>,
    pub displayed_scale: f64,
}

impl AnnotationBridge {
    pub fn begin_seg_stroke(
        &mut self,
        panel: PanelKind,
        t: u32,
        voxel: [f64; 3],
        erase: bool,
        slice_rotation: DQuat,
        plane_normal: Option<DVec3>,
    ) -> Result<bool, AnnotationError> {
        let shape = choose_brush_shape(self.brush_3d, panel, slice_rotation, plane_normal);
        self.begin_seg_stroke_with_shape(panel, t, voxel, erase, shape)
    }

    pub fn begin_seg_stroke_3d_sphere(
        &mut self,
        t: u32,
        voxel: [f64; 3],
        erase: bool,
    ) -> Result<bool, AnnotationError> {
        self.begin_seg_stroke_with_shape(PanelKind::Volume3D, t, voxel, erase, BrushShape::Sphere3D)
    }

    fn begin_seg_stroke_with_shape(
        &mut self,
        panel: PanelKind,
        t: u32,
        voxel: [f64; 3],
        erase: bool,
        shape: BrushShape,
    ) -> Result<bool, AnnotationError> {
        if self.is_active_seg_read_only() {
            return Ok(false);
        }
        self.cancel_pending_seg_job_and_wait();
        let _ = self.finish_seg_stroke(false);
        let Some(ch) = self.active_seg_channel else {
            return Ok(false);
        };
        if !erase && !self.is_active_label_valid(ch) {
            return Ok(false);
        }
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let label_id = if erase { 0 } else { self.active_label_id };
        let erase_only = if erase && !self.erase_any_label {
            Some(self.active_label_id)
        } else {
            None
        };
        let params = BrushParams {
            channel_id: ch,
            t,
            label_id,
            shape,
            radius_voxels: self.brush_radius,
            spacing_um: self.manifest.effective_spacing_micrometers(),
            physical_radius: self.brush_physical,
            only_unlabeled: !self.brush_overwrite_others,
            erase_only_label: erase_only,
        };
        let stroke = ActiveSegStroke::begin(seg, panel, params, voxel)?;
        let changed = !stroke.pending_gpu.is_empty();
        self.active_stroke = Some(stroke);
        Ok(changed)
    }

    pub fn move_seg_stroke(&mut self, voxel: [f64; 3]) -> Result<bool, AnnotationError> {
        let (Some(stroke), Some(seg)) = (self.active_stroke.as_mut(), self.seg.as_mut()) else {
            return Ok(false);
        };
        stroke.move_to(seg, voxel)
    }

    pub fn finish_seg_stroke(&mut self, cancel: bool) -> Result<bool, AnnotationError> {
        let Some(stroke) = self.active_stroke.take() else {
            return Ok(false);
        };
        if cancel {
            self.full_sync_needed = true;
            return Ok(true);
        }
        if stroke.touched_l0.is_empty() {
            return Ok(false);
        }
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let step_name = if stroke.params.label_id == 0 {
            "Erase"
        } else {
            "Brush"
        };
        let dirty = match seg.apply_l0_edits(step_name, stroke.touched_l0) {
            Ok(d) => d,
            Err(err) => {
                self.full_sync_needed = true;
                return Err(err);
            }
        };
        let changed = !dirty.is_empty();
        self.dirty_chunks.extend(dirty);
        Ok(changed)
    }

    pub fn paint_at(
        &mut self,
        t: u32,
        voxel: [f64; 3],
        erase: bool,
        plane_normal: Option<DVec3>,
    ) -> Result<bool, AnnotationError> {
        if self.is_active_seg_read_only() {
            return Ok(false);
        }
        self.cancel_pending_seg_job_and_wait();
        let _ = self.finish_seg_stroke(false);
        let Some(ch) = self.active_seg_channel else {
            return Ok(false);
        };
        if !erase && !self.is_active_label_valid(ch) {
            return Ok(false);
        }
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let shape = if self.brush_3d {
            BrushShape::Sphere3D
        } else if let Some(n) = plane_normal {
            BrushShape::DiskNormal([n.x, n.y, n.z])
        } else {
            BrushShape::DiskXy
        };
        let label_id = if erase { 0 } else { self.active_label_id };
        let erase_only = if erase && !self.erase_any_label {
            Some(self.active_label_id)
        } else {
            None
        };
        let dirty = apply_brush_stroke(
            seg,
            &BrushParams {
                channel_id: ch,
                t,
                label_id,
                shape,
                radius_voxels: self.brush_radius,
                spacing_um: self.manifest.effective_spacing_micrometers(),
                physical_radius: self.brush_physical,
                only_unlabeled: !self.brush_overwrite_others,
                erase_only_label: erase_only,
            },
            &[voxel],
        )?;
        let changed = !dirty.is_empty();
        self.dirty_chunks.extend(dirty);
        Ok(changed)
    }

    pub(crate) fn build_fill_params(&self, req: &FillSeedRequest) -> Option<ConnectedFillParams> {
        if self.is_active_seg_read_only() {
            return None;
        }
        let ch = self.active_seg_channel?;
        let seg = self.seg.as_ref()?;
        if let Ok(channels) = seg.list_channels()
            && !channels.iter().any(|c| c.id == ch && c.visible)
        {
            return None;
        }
        if let Ok(labels) = seg.list_labels(ch)
            && !labels
                .iter()
                .any(|l| l.label_id == self.active_label_id && l.visible && !l.locked)
        {
            return None;
        }
        let (stored_min, stored_max) = self
            .manifest
            .channels
            .get(req.source_channel as usize)
            .map(|c| {
                let [a, b] = c.valid_observed_range;
                if a.is_finite() && b.is_finite() && b > a {
                    (c.source_to_package(a) as f32, c.source_to_package(b) as f32)
                } else {
                    (f32::from(c.package_range[0]), f32::from(c.package_range[1]))
                }
            })
            .unwrap_or((0.0, f32::from(self.manifest.intensity_type.max_value())));

        let criterion = if let Some([iso_lo, iso_hi]) = req.iso_range {
            FillCriterion::Iso {
                min: iso_lo,
                max: iso_hi.max(iso_lo),
                max_seed_search_voxels: (2.0 * req.displayed_scale.max(1.0)).max(2.0),
            }
        } else if self.fill_absolute_mode {
            let lo_frac = (self.fill_abs_low_pct / 100.0).clamp(0.0, 1.0);
            let hi_frac = (self.fill_abs_high_pct / 100.0).clamp(lo_frac, 1.0);
            let span = stored_max - stored_min;
            FillCriterion::RawRange {
                min: stored_min + span * lo_frac,
                max: stored_min + span * hi_frac,
            }
        } else {
            FillCriterion::Relative {
                percent: self.fill_tolerance_pct,
                stored_min,
                stored_max,
                invert: self.fill_invert,
            }
        };
        Some(ConnectedFillParams {
            seg_channel_id: ch,
            source_channel: req.source_channel,
            t: req.t,
            label_id: self.active_label_id,
            seed_voxel: req.voxel,
            seed_ray_voxel: req.seed_ray_voxel,
            criterion,
            max_radius_voxels: self.fill_max_radius_enabled.then_some(self.fill_max_radius),
            scope: self.fill_scope,
            only_unlabeled: !self.fill_overwrite_others,
            max_voxels: None,
        })
    }

    pub fn fill_at(
        &mut self,
        reader: &PackageReader,
        req: &FillSeedRequest,
    ) -> Result<usize, AnnotationError> {
        self.cancel_pending_seg_job_and_wait();
        let _ = self.finish_seg_stroke(false);
        let Some(params) = self.build_fill_params(req) else {
            return Ok(0);
        };
        let Some(seg) = self.seg.as_mut() else {
            return Ok(0);
        };
        let res = connected_fill(seg, reader, &params)?;
        if res.seed_rejected {
            self.last_op_summary = Some("Seed outside interval".to_string());
            return Ok(0);
        }
        self.dirty_chunks.extend(res.dirty_chunks);
        self.last_op_summary = Some(format!("Filled {} voxels", res.filled_voxels));
        Ok(res.filled_voxels)
    }

    pub fn erase_component_at(
        &mut self,
        t: u32,
        voxel: [u32; 3],
    ) -> Result<usize, AnnotationError> {
        if self.is_active_seg_read_only() {
            return Ok(0);
        }
        self.cancel_pending_seg_job_and_wait();
        let _ = self.finish_seg_stroke(false);
        let Some(ch) = self.active_seg_channel else {
            return Ok(0);
        };
        let Some(seg) = self.seg.as_mut() else {
            return Ok(0);
        };
        let only = (!self.erase_any_label).then_some(self.active_label_id);
        let res = erase_connected_component(seg, ch, t, voxel, only, self.fill_scope, None)?;
        self.dirty_chunks.extend(res.dirty_chunks);
        self.last_op_summary = Some(format!("Erased {} voxels", res.filled_voxels));
        Ok(res.filled_voxels)
    }

    pub fn undo_seg(&mut self) -> Result<bool, AnnotationError> {
        if self.active_stroke.is_some() {
            return Ok(false);
        }
        self.cancel_pending_seg_job_and_wait();
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let dirty = seg.undo()?;
        let changed = !dirty.is_empty();
        self.dirty_chunks.extend(dirty);
        Ok(changed)
    }

    pub fn redo_seg(&mut self) -> Result<bool, AnnotationError> {
        if self.active_stroke.is_some() {
            return Ok(false);
        }
        self.cancel_pending_seg_job_and_wait();
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let dirty = seg.redo()?;
        let changed = !dirty.is_empty();
        self.dirty_chunks.extend(dirty);
        Ok(changed)
    }

    pub fn undo_tracks(&mut self) -> Result<bool, AnnotationError> {
        if self.drag_track_override.is_some() {
            return Ok(false);
        }
        let Some(tracks) = self.tracks.as_mut() else {
            return Ok(false);
        };
        let changed = tracks.undo()?;
        if changed {
            self.reconcile_track_selection();
        }
        Ok(changed)
    }

    pub fn redo_tracks(&mut self) -> Result<bool, AnnotationError> {
        if self.drag_track_override.is_some() {
            return Ok(false);
        }
        let Some(tracks) = self.tracks.as_mut() else {
            return Ok(false);
        };
        let changed = tracks.redo()?;
        if changed {
            self.reconcile_track_selection();
        }
        Ok(changed)
    }

    pub fn has_visible_selected_track(&self) -> bool {
        let Some(tid) = self.active_track_id else {
            return false;
        };
        let Some(tr) = self.track_record(tid) else {
            return false;
        };
        if !tr.visible {
            return false;
        }
        self.track_channels()
            .iter()
            .any(|c| c.id == tr.channel_id && c.visible)
    }

    fn reconcile_track_selection(&mut self) {
        let Some(tracks) = self.tracks.as_ref() else {
            self.active_track_id = None;
            self.hovered_track_id = None;
            self.drag_track_override = None;
            return;
        };
        if let Some(tid) = self.active_track_id {
            let valid = tracks.get_track(tid).ok().flatten().is_some_and(|tr| {
                self.active_track_channel
                    .is_none_or(|ch| tr.channel_id == ch)
            });
            if !valid {
                self.active_track_id = self
                    .active_track_channel
                    .and_then(|ch| tracks.list_tracks(ch).ok())
                    .and_then(|list| list.first().map(|t| t.id));
            }
        }
        if let Some(htid) = self.hovered_track_id
            && tracks.get_track(htid).ok().flatten().is_none()
        {
            self.hovered_track_id = None;
        }
        if let Some((dtid, _, _)) = self.drag_track_override
            && tracks.get_track(dtid).ok().flatten().is_none()
        {
            self.drag_track_override = None;
        }
    }

    pub fn export_seg_tiff(&mut self, t: u32, dest: &Path) -> Result<(), AnnotationError> {
        let ch = self
            .active_seg_channel
            .ok_or_else(|| AnnotationError::InvalidInput("no active seg channel".into()))?;
        self.export_seg_tiff_for_channel(ch, t, dest)
    }

    pub fn export_seg_tiff_for_channel(
        &mut self,
        ch: u32,
        t: u32,
        dest: &Path,
    ) -> Result<(), AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        export_labels_tiff_16bit(seg, ch, t, dest)
    }

    pub fn export_seg_tiff_range(
        &mut self,
        first_t: u32,
        last_t: u32,
        layout: TiffExportLayout,
        dest: &Path,
        base_name: &str,
    ) -> Result<usize, AnnotationError> {
        let ch = self
            .active_seg_channel
            .ok_or_else(|| AnnotationError::InvalidInput("no active seg channel".into()))?;
        self.export_seg_tiff_range_for_channel(ch, first_t, last_t, layout, dest, base_name)
    }

    pub fn export_seg_tiff_range_for_channel(
        &mut self,
        ch: u32,
        first_t: u32,
        last_t: u32,
        layout: TiffExportLayout,
        dest: &Path,
        base_name: &str,
    ) -> Result<usize, AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        export_labels_tiff_range(seg, ch, first_t, last_t, layout, dest, base_name)
    }

    pub fn save_seg_sqlite(&mut self, dest: &Path) -> Result<(), AnnotationError> {
        let seg = self
            .seg
            .as_mut()
            .ok_or_else(|| AnnotationError::InvalidInput("annotations not initialized".into()))?;
        seg.save_atomic(dest)?;
        seg.mark_all_clean();
        self.last_seg_save_path = Some(dest.to_path_buf());
        Ok(())
    }

    pub fn convert_seg_to_tracks(
        &mut self,
        seg_channel_id: u32,
        name: &str,
        label_filter: Option<&HashSet<u16>>,
    ) -> Result<usize, AnnotationError> {
        let (Some(seg), Some(tracks)) = (self.seg.as_mut(), self.tracks.as_mut()) else {
            return Err(AnnotationError::InvalidInput(
                "annotations not initialized".into(),
            ));
        };
        let res = convert_segmentation_to_tracks(
            seg,
            tracks,
            seg_channel_id,
            self.manifest.timepoint_count,
            self.manifest.effective_spacing_micrometers(),
            name,
            label_filter,
        )?;
        self.select_track_channel(res.channel.id);
        Ok(res.track_count)
    }
}
