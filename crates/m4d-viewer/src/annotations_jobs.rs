use crate::annotations::{
    AnnotationBridge, PendingFillJob, PendingMorphJob, PendingSegJob, SegJobStatus,
};
use crate::annotations_edit::FillSeedRequest;
use m4d_annotations::{
    AnnotationError, FillLabelBarrier, MorphOp, MorphologyParams, MorphologySnapshot,
    apply_connected_region, apply_morphology_result, compute_morphology, find_connected_region,
};
use m4d_format::PackageReader;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;

fn morph_done_label(op: MorphOp) -> &'static str {
    match op {
        MorphOp::Dilate => "Dilate",
        MorphOp::Erode => "Erode",
        MorphOp::Open => "Open",
        MorphOp::Close => "Close",
    }
}

impl AnnotationBridge {
    pub fn set_wakeup(&mut self, wakeup: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.wakeup = wakeup.clone();
        self.roi_jobs.set_wakeup(wakeup);
    }

    pub fn is_seg_job_running(&self) -> bool {
        self.pending_job.is_some()
    }

    pub fn pending_seg_job_status(&self) -> Option<SegJobStatus> {
        match self.pending_job.as_ref()? {
            PendingSegJob::Fill(job) => Some(SegJobStatus::Fill {
                visited_voxels: job.progress.load(Ordering::Relaxed),
            }),
            PendingSegJob::Morph(job) => Some(SegJobStatus::Morph {
                label: job.summary_label,
                done_chunks: job.progress.load(Ordering::Relaxed).min(job.total_chunks),
                total_chunks: job.total_chunks,
            }),
        }
    }

    pub fn cancel_pending_seg_job(&mut self) {
        self.cancel_pending_seg_job_and_wait();
    }

    pub fn cancel_pending_seg_job_and_wait(&mut self) {
        let Some(job) = self.pending_job.take() else {
            return;
        };
        match job {
            PendingSegJob::Fill(mut fill) => {
                fill.cancel.store(true, Ordering::Relaxed);
                if let Some(handle) = fill.worker.take() {
                    let _ = handle.join();
                }
                self.last_op_summary = Some("Fill canceled".to_string());
            }
            PendingSegJob::Morph(mut morph) => {
                morph.cancel.store(true, Ordering::Relaxed);
                if let Some(handle) = morph.worker.take() {
                    let _ = handle.join();
                }
                self.last_op_summary = Some("Morphology canceled".to_string());
            }
        }
    }

    pub fn start_fill_at(&mut self, reader: Arc<PackageReader>, req: &FillSeedRequest) -> bool {
        if self.pending_job.is_some() {
            return false;
        }
        let _ = self.finish_seg_stroke(false);
        let Some(params) = self.build_fill_params(req) else {
            return false;
        };
        let Some(seg) = self.seg_write() else {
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
        let wakeup = self.wakeup.clone();
        let worker = std::thread::spawn(move || {
            let res = find_connected_region(
                &reader,
                &params,
                Some(&barrier),
                Some(&cancel_w),
                Some(&progress_w),
            );
            let _ = tx.send(res);
            if let Some(cb) = wakeup {
                cb();
            }
        });
        self.pending_job = Some(PendingSegJob::Fill(PendingFillJob {
            params,
            cancel,
            progress,
            rx,
            worker: Some(worker),
        }));
        true
    }

    pub fn start_expand_shrink(&mut self, t: u32) -> Result<bool, AnnotationError> {
        if self.pending_job.is_some()
            || self.is_active_seg_read_only()
            || self.expand_shrink_voxels == 0
        {
            return Ok(false);
        }
        let delta = self.expand_shrink_voxels;
        let op = if delta > 0 {
            MorphOp::Dilate
        } else {
            MorphOp::Erode
        };
        let label = if delta > 0 { "Expanding" } else { "Shrinking" };
        self.spawn_morphology_job(
            t,
            op,
            f64::from(delta.unsigned_abs()),
            false,
            [1.0, 1.0, 1.0],
            label,
            Some(delta),
        )
    }

    pub fn start_morphology(&mut self, t: u32, op: MorphOp) -> Result<bool, AnnotationError> {
        if self.pending_job.is_some() || self.is_active_seg_read_only() {
            return Ok(false);
        }
        let label = match op {
            MorphOp::Dilate => "Dilating",
            MorphOp::Erode => "Eroding",
            MorphOp::Open => "Opening",
            MorphOp::Close => "Closing",
        };
        let spacing = self.manifest.effective_spacing_micrometers();
        self.spawn_morphology_job(
            t,
            op,
            self.morph_radius,
            self.morph_physical,
            spacing,
            label,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_morphology_job(
        &mut self,
        t: u32,
        op: MorphOp,
        radius: f64,
        physical_radius: bool,
        spacing_um: [f64; 3],
        summary_label: &'static str,
        expand_shrink_delta: Option<i32>,
    ) -> Result<bool, AnnotationError> {
        let _ = self.finish_seg_stroke(false);
        let Some(ch) = self.active_seg_channel else {
            return Ok(false);
        };
        if !self.is_active_label_valid(ch) {
            return Ok(false);
        }
        let params = MorphologyParams {
            channel_id: ch,
            t,
            target_label: self.active_label_id,
            op,
            radius,
            physical_radius,
            spacing_um,
            overwrite_others: self.expand_shrink_overwrite_others,
        };
        let Some(seg) = self.seg_write() else {
            return Ok(false);
        };
        let snapshot = MorphologySnapshot::from_store(seg, &params)?;
        if snapshot.is_empty() {
            self.last_op_summary = Some("No voxels to modify".to_string());
            return Ok(false);
        }
        let total_chunks = snapshot.estimated_work_chunks();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let cancel_w = Arc::clone(&cancel);
        let progress_w = Arc::clone(&progress);
        let wakeup = self.wakeup.clone();
        let worker = std::thread::spawn(move || {
            let res = compute_morphology(&snapshot, &params, Some(&cancel_w), Some(&progress_w));
            let _ = tx.send(res);
            if let Some(cb) = wakeup {
                cb();
            }
        });
        self.pending_job = Some(PendingSegJob::Morph(PendingMorphJob {
            params,
            summary_label,
            expand_shrink_delta,
            total_chunks,
            cancel,
            progress,
            rx,
            worker: Some(worker),
        }));
        Ok(true)
    }

    pub fn poll_pending_seg_job(&mut self) -> bool {
        let ready = match self.pending_job.as_ref() {
            None => return false,
            Some(PendingSegJob::Fill(job)) => match job.rx.try_recv() {
                Ok(res) => Some(PendingReady::Fill(res)),
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => None,
            },
            Some(PendingSegJob::Morph(job)) => match job.rx.try_recv() {
                Ok(res) => Some(PendingReady::Morph(res)),
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(mpsc::TryRecvError::Disconnected) => None,
            },
        };
        let Some(job) = self.pending_job.take() else {
            return false;
        };
        match (job, ready) {
            (PendingSegJob::Fill(mut fill), Some(PendingReady::Fill(result))) => {
                if let Some(handle) = fill.worker.take() {
                    let _ = handle.join();
                }
                self.finish_polled_fill(&fill.params, result)
            }
            (PendingSegJob::Morph(mut morph), Some(PendingReady::Morph(result))) => {
                if let Some(handle) = morph.worker.take() {
                    let _ = handle.join();
                }
                self.finish_polled_morph(&morph.params, morph.expand_shrink_delta, result)
            }
            (PendingSegJob::Fill(mut fill), _) => {
                if let Some(handle) = fill.worker.take() {
                    let _ = handle.join();
                }
                self.last_op_summary = Some("Fill failed: worker stopped".to_string());
                false
            }
            (PendingSegJob::Morph(mut morph), _) => {
                if let Some(handle) = morph.worker.take() {
                    let _ = handle.join();
                }
                self.last_op_summary = Some("Morphology failed: worker stopped".to_string());
                false
            }
        }
    }

    fn finish_polled_fill(
        &mut self,
        params: &m4d_annotations::ConnectedFillParams,
        result: Result<m4d_annotations::ConnectedRegion, AnnotationError>,
    ) -> bool {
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
                if self.active_stroke.is_some()
                    || !self.can_commit_to_label(params.seg_channel_id, params.label_id)
                {
                    self.last_op_summary = Some("Fill canceled".to_string());
                    return false;
                }
                let Some(seg) = self.seg_write() else {
                    return false;
                };
                match apply_connected_region(seg, params, &region) {
                    Ok(res) => {
                        self.dirty_chunks.extend(res.dirty_chunks);
                        self.last_op_summary = Some(format!("Filled {} voxels", res.filled_voxels));
                        res.filled_voxels > 0
                    }
                    Err(err) => {
                        self.last_op_summary = Some(format!("Fill failed: {err}"));
                        false
                    }
                }
            }
            Err(err) => {
                self.last_op_summary = Some(format!("Fill failed: {err}"));
                false
            }
        }
    }

    fn finish_polled_morph(
        &mut self,
        params: &MorphologyParams,
        expand_shrink_delta: Option<i32>,
        result: Result<m4d_annotations::MorphologyDelta, AnnotationError>,
    ) -> bool {
        match result {
            Ok(delta) if delta.canceled => {
                self.last_op_summary = Some("Morphology canceled".to_string());
                false
            }
            Ok(delta) => {
                if self.active_stroke.is_some()
                    || !self.can_commit_to_label(params.channel_id, params.target_label)
                {
                    self.last_op_summary = Some("Morphology canceled".to_string());
                    return false;
                }
                let Some(seg) = self.seg_write() else {
                    return false;
                };
                match apply_morphology_result(seg, params, &delta) {
                    Ok(res) => {
                        self.dirty_chunks.extend(res.dirty_chunks);
                        self.last_op_summary = Some(match expand_shrink_delta {
                            Some(_) if res.changed_voxels == 0 => "No voxels changed".to_string(),
                            Some(d) if d >= 0 => format!("Expanded by {d} vox"),
                            Some(d) => format!("Shrank by {} vox", -d),
                            None => format!(
                                "{}: {} voxels",
                                morph_done_label(params.op),
                                res.changed_voxels
                            ),
                        });
                        res.changed_voxels > 0
                    }
                    Err(err) => {
                        self.last_op_summary = Some(format!("Morphology failed: {err}"));
                        false
                    }
                }
            }
            Err(err) => {
                self.last_op_summary = Some(format!("Morphology failed: {err}"));
                false
            }
        }
    }

    fn can_commit_to_label(&self, channel_id: u32, label_id: u16) -> bool {
        let Some(seg) = self.seg.as_ref() else {
            return false;
        };
        let ch_ok = seg
            .list_channels()
            .ok()
            .is_some_and(|list| list.iter().any(|c| c.id == channel_id && !c.read_only));
        let lbl_ok = label_id == 0
            || seg
                .list_labels(channel_id)
                .ok()
                .is_some_and(|list| list.iter().any(|l| l.label_id == label_id && !l.locked));
        ch_ok && lbl_ok
    }
}

enum PendingReady {
    Fill(Result<m4d_annotations::ConnectedRegion, AnnotationError>),
    Morph(Result<m4d_annotations::MorphologyDelta, AnnotationError>),
}
