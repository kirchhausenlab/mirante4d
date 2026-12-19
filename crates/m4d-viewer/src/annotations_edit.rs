use crate::annotations::{AnnotationBridge, PendingFillJob};
use crate::seg_stroke::{ActiveSegStroke, choose_brush_shape};
use crate::state::PanelKind;
use glam::{DQuat, DVec3};
use m4d_annotations::{
    AnnotationError, BrushParams, BrushShape, ConnectedFillParams, FillCriterion, FillLabelBarrier,
    MorphOp, MorphologyParams, TiffExportLayout, apply_brush_stroke, apply_connected_region,
    apply_morphology, connected_fill, convert_segmentation_to_tracks, erase_connected_component,
    expand_or_shrink_label, export_labels_tiff_16bit, export_labels_tiff_range,
    find_connected_region,
};
use m4d_format::PackageReader;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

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
        self.cancel_pending_fill_and_wait();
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
        let dirty = seg.apply_l0_edits(step_name, stroke.touched_l0)?;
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
        self.cancel_pending_fill_and_wait();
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

    fn build_fill_params(&self, req: &FillSeedRequest) -> Option<ConnectedFillParams> {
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

    pub fn is_fill_running(&self) -> bool {
        self.pending_fill.is_some()
    }

    pub fn pending_fill_progress(&self) -> Option<usize> {
        self.pending_fill
            .as_ref()
            .map(|j| j.progress.load(Ordering::Relaxed))
    }

    pub fn cancel_pending_fill(&mut self) {
        self.cancel_pending_fill_and_wait();
    }

    pub fn cancel_pending_fill_and_wait(&mut self) {
        if let Some(mut job) = self.pending_fill.take() {
            job.cancel.store(true, Ordering::Relaxed);
            if let Some(handle) = job.worker.take() {
                let _ = handle.join();
            }
            self.last_op_summary = Some("Fill canceled".to_string());
        }
    }

    pub fn start_fill_at(&mut self, reader: Arc<PackageReader>, req: &FillSeedRequest) -> bool {
        if self.pending_fill.is_some() {
            return false;
        }
        let _ = self.finish_seg_stroke(false);
        let Some(params) = self.build_fill_params(req) else {
            return false;
        };
        let Some(seg) = self.seg.as_mut() else {
            return false;
        };
        let Ok(barrier) = FillLabelBarrier::from_store(seg, &params) else {
            return false;
        };
        if barrier.is_target_locked() {
            return false;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let cancel_w = Arc::clone(&cancel);
        let progress_w = Arc::clone(&progress);
        let worker = std::thread::spawn(move || {
            let res = find_connected_region(
                &reader,
                &params,
                Some(&barrier),
                Some(&cancel_w),
                Some(&progress_w),
            );
            let _ = tx.send(res);
        });
        self.pending_fill = Some(PendingFillJob {
            params,
            cancel,
            progress,
            rx,
            worker: Some(worker),
        });
        true
    }

    pub fn poll_pending_fill(&mut self) -> bool {
        let Some(job) = self.pending_fill.as_ref() else {
            return false;
        };
        match job.rx.try_recv() {
            Ok(result) => {
                let mut job = self.pending_fill.take().unwrap();
                if let Some(handle) = job.worker.take() {
                    let _ = handle.join();
                }
                match result {
                    Ok(region) if region.canceled => {
                        self.last_op_summary = Some("Fill canceled".to_string());
                        false
                    }
                    Ok(region) if region.seed_rejected => {
                        self.last_op_summary = Some("Seed outside interval".to_string());
                        false
                    }
                    Ok(region) => {
                        if self.active_stroke.is_some() {
                            self.last_op_summary = Some("Fill canceled".to_string());
                            return false;
                        }
                        if let Some(seg) = self.seg.as_mut() {
                            let ch_ok = seg.list_channels().ok().is_some_and(|list| {
                                list.iter()
                                    .any(|c| c.id == job.params.seg_channel_id && !c.read_only)
                            });
                            let lbl_ok = job.params.label_id == 0
                                || seg.list_labels(job.params.seg_channel_id).ok().is_some_and(
                                    |list| {
                                        list.iter()
                                            .any(|l| l.label_id == job.params.label_id && !l.locked)
                                    },
                                );
                            if !ch_ok || !lbl_ok {
                                self.last_op_summary = Some("Fill canceled".to_string());
                                return false;
                            }
                            match apply_connected_region(seg, &job.params, &region) {
                                Ok(res) => {
                                    self.dirty_chunks.extend(res.dirty_chunks);
                                    self.last_op_summary =
                                        Some(format!("Filled {} voxels", res.filled_voxels));
                                    res.filled_voxels > 0
                                }
                                Err(err) => {
                                    self.last_op_summary = Some(format!("Fill failed: {err}"));
                                    false
                                }
                            }
                        } else {
                            false
                        }
                    }
                    Err(err) => {
                        self.last_op_summary = Some(format!("Fill failed: {err}"));
                        false
                    }
                }
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                if let Some(mut job) = self.pending_fill.take()
                    && let Some(handle) = job.worker.take()
                {
                    let _ = handle.join();
                }
                false
            }
        }
    }

    pub fn fill_at(
        &mut self,
        reader: &PackageReader,
        req: &FillSeedRequest,
    ) -> Result<usize, AnnotationError> {
        self.cancel_pending_fill_and_wait();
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
        self.cancel_pending_fill_and_wait();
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

    pub fn run_expand_shrink(&mut self, t: u32) -> Result<bool, AnnotationError> {
        if self.is_active_seg_read_only() {
            return Ok(false);
        }
        self.cancel_pending_fill_and_wait();
        let _ = self.finish_seg_stroke(false);
        let Some(ch) = self.active_seg_channel else {
            return Ok(false);
        };
        if !self.is_active_label_valid(ch) {
            return Ok(false);
        }
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let dirty = expand_or_shrink_label(
            seg,
            ch,
            t,
            self.active_label_id,
            self.expand_shrink_voxels,
            self.expand_shrink_overwrite_others,
        )?;
        let changed = !dirty.is_empty();
        self.dirty_chunks.extend(dirty);
        self.last_op_summary = Some(if self.expand_shrink_voxels >= 0 {
            format!("Expanded by {} vox", self.expand_shrink_voxels)
        } else {
            format!("Shrank by {} vox", -self.expand_shrink_voxels)
        });
        Ok(changed)
    }

    pub fn run_morphology(&mut self, t: u32, op: MorphOp) -> Result<bool, AnnotationError> {
        if self.is_active_seg_read_only() {
            return Ok(false);
        }
        self.cancel_pending_fill_and_wait();
        let _ = self.finish_seg_stroke(false);
        let Some(ch) = self.active_seg_channel else {
            return Ok(false);
        };
        if !self.is_active_label_valid(ch) {
            return Ok(false);
        }
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let dirty = apply_morphology(
            seg,
            &MorphologyParams {
                channel_id: ch,
                t,
                target_label: self.active_label_id,
                op,
                radius: self.morph_radius,
                physical_radius: self.morph_physical,
                spacing_um: self.manifest.effective_spacing_micrometers(),
                overwrite_others: self.expand_shrink_overwrite_others,
            },
        )?;
        let changed = !dirty.is_empty();
        self.dirty_chunks.extend(dirty);
        Ok(changed)
    }

    pub fn undo_seg(&mut self) -> Result<bool, AnnotationError> {
        if self.active_stroke.is_some() {
            return Ok(false);
        }
        self.cancel_pending_fill_and_wait();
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
        self.cancel_pending_fill_and_wait();
        let Some(seg) = self.seg.as_mut() else {
            return Ok(false);
        };
        let dirty = seg.redo()?;
        let changed = !dirty.is_empty();
        self.dirty_chunks.extend(dirty);
        Ok(changed)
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
