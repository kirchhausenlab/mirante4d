use crate::roi_results::{MeasureRow, MeasureSourceRef, PlotChannelSeries, PlotData};
use m4d_annotations::{
    AnnotationError, LineSampleMode, ProfileBrickCache, RoiShape, measure_discrete_roi,
    measure_seg_labels_readonly, sample_line_profile,
};
use m4d_format::PackageReader;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::JoinHandle;

#[derive(Debug, Clone)]
pub enum MeasureJobKind {
    Rois {
        targets: Vec<(String, MeasureSourceRef, RoiShape, Option<u32>)>,
        intensity_channels: Vec<(u32, String)>,
        timepoints: Vec<u32>,
    },
    SegLabels {
        seg_db_path: PathBuf,
        seg_channel_id: u32,
        target_labels: Option<HashSet<u16>>,
        label_names: Vec<(u16, String)>,
        intensity_channels: Vec<(u32, String)>,
        timepoints: Vec<u32>,
    },
}

pub struct PendingMeasureJob {
    pub is_seg_job: bool,
    pub cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<Result<Vec<MeasureRow>, AnnotationError>>,
    pub worker: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct LiveProfileRequest {
    pub generation: u64,
    pub reader: Arc<PackageReader>,
    pub p0: [f64; 3],
    pub p1: [f64; 3],
    pub thickness_voxels: u32,
    pub channels: Vec<(u32, String, [f32; 3])>,
    pub t: u32,
    pub spacing_um: [f64; 3],
    pub unit_scale: f64,
    pub x_label: String,
    pub title: String,
}

struct LiveShared {
    latest_req: Option<LiveProfileRequest>,
    stop: bool,
}

pub struct LiveProfileWorker {
    shared: Arc<(Mutex<LiveShared>, Condvar)>,
    cancel_flag: Arc<AtomicBool>,
    active_gen: Arc<AtomicU64>,
    completed_gen: Arc<AtomicU64>,
    rx: mpsc::Receiver<(u64, Result<PlotData, AnnotationError>)>,
    worker: Option<JoinHandle<()>>,
    wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl LiveProfileWorker {
    fn spawn(wakeup: Option<Arc<dyn Fn() + Send + Sync>>) -> Self {
        let shared = Arc::new((
            Mutex::new(LiveShared {
                latest_req: None,
                stop: false,
            }),
            Condvar::new(),
        ));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let active_gen = Arc::new(AtomicU64::new(0));
        let completed_gen = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel();

        let shared_w = Arc::clone(&shared);
        let cancel_w = Arc::clone(&cancel_flag);
        let active_w = Arc::clone(&active_gen);
        let completed_w = Arc::clone(&completed_gen);
        let wakeup_w = wakeup.clone();

        let worker = std::thread::spawn(move || {
            let mut cache = ProfileBrickCache::default();
            let mut last_pkg_id = None;
            loop {
                let req = {
                    let (lock, cv) = &*shared_w;
                    let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
                    while guard.latest_req.is_none() && !guard.stop {
                        guard = cv.wait(guard).unwrap_or_else(|p| p.into_inner());
                    }
                    if guard.stop {
                        break;
                    }
                    guard.latest_req.take()
                };
                let Some(req) = req else {
                    continue;
                };
                let pkg_id = req.reader.manifest().package_identifier;
                if last_pkg_id != Some(pkg_id) {
                    cache.clear();
                    last_pkg_id = Some(pkg_id);
                }
                cancel_w.store(false, Ordering::Release);
                if active_w.load(Ordering::Acquire) != req.generation {
                    continue;
                }
                let mut series = Vec::with_capacity(req.channels.len());
                let mut err_opt = None;
                for (ch_idx, name, color_srgb) in &req.channels {
                    if active_w.load(Ordering::Acquire) != req.generation
                        || cancel_w.load(Ordering::Acquire)
                    {
                        err_opt = None;
                        series.clear();
                        break;
                    }
                    match sample_line_profile(
                        &req.reader,
                        &mut cache,
                        req.p0,
                        req.p1,
                        req.thickness_voxels,
                        *ch_idx,
                        req.t,
                        req.spacing_um,
                        req.unit_scale,
                        LineSampleMode::Trilinear,
                        &cancel_w,
                    ) {
                        Ok(prof) => {
                            series.push(PlotChannelSeries {
                                channel_idx: *ch_idx,
                                name: name.clone(),
                                color_srgb: *color_srgb,
                                xs: prof.distances,
                                ys: prof.values,
                            });
                        }
                        Err(e) => {
                            err_opt = Some(e);
                            break;
                        }
                    }
                }
                if active_w.load(Ordering::Acquire) != req.generation {
                    continue;
                }
                completed_w.store(req.generation, Ordering::Release);
                let payload = match err_opt {
                    Some(e) => Err(e),
                    None if series.is_empty() => continue,
                    None => Ok(PlotData {
                        title: req.title,
                        x_label: req.x_label,
                        is_time_series: false,
                        line_p0: Some(req.p0),
                        line_p1: Some(req.p1),
                        series,
                        timepoints: Vec::new(),
                    }),
                };
                let _ = tx.send((req.generation, payload));
                if let Some(ref cb) = wakeup_w {
                    cb();
                }
            }
        });

        Self {
            shared,
            cancel_flag,
            active_gen,
            completed_gen,
            rx,
            worker: Some(worker),
            wakeup,
        }
    }

    fn submit(&self, req: LiveProfileRequest) {
        self.active_gen.store(req.generation, Ordering::Release);
        self.cancel_flag.store(true, Ordering::Release);
        let (lock, cv) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        guard.latest_req = Some(req);
        cv.notify_one();
    }

    fn is_pending(&self) -> bool {
        let active = self.active_gen.load(Ordering::Acquire);
        active > 0 && self.completed_gen.load(Ordering::Acquire) < active
    }

    fn poll(&self) -> Option<(u64, Result<PlotData, AnnotationError>)> {
        let mut latest = None;
        let active = self.active_gen.load(Ordering::Acquire);
        while let Ok((job_gen, res)) = self.rx.try_recv() {
            if job_gen == active {
                latest = Some((job_gen, res));
            }
        }
        latest
    }

    fn stop_and_join(&mut self) {
        self.cancel_flag.store(true, Ordering::Release);
        {
            let (lock, cv) = &*self.shared;
            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            guard.latest_req = None;
            guard.stop = true;
            cv.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LiveProfileWorker {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

#[derive(Default)]
pub struct RoiJobPool {
    pending_measure: Option<PendingMeasureJob>,
    live_worker: Option<LiveProfileWorker>,
    live_gen_counter: u64,
    pub last_live_plot: Option<PlotData>,
    wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl RoiJobPool {
    pub fn set_wakeup(&mut self, wakeup: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.wakeup = wakeup.clone();
        if let Some(w) = self.live_worker.as_mut() {
            w.wakeup = wakeup;
        }
    }

    pub fn is_measure_running(&self) -> bool {
        self.pending_measure.is_some()
    }

    pub fn is_seg_measure_running(&self) -> bool {
        self.pending_measure.as_ref().is_some_and(|j| j.is_seg_job)
    }

    pub fn is_live_profile_pending(&self) -> bool {
        self.live_worker
            .as_ref()
            .is_some_and(LiveProfileWorker::is_pending)
    }

    pub fn start_measure(
        &mut self,
        reader: Arc<PackageReader>,
        kind: MeasureJobKind,
        spacing_um: [f64; 3],
        unit_scale: f64,
        unit_symbol: String,
    ) -> bool {
        if self.pending_measure.is_some() {
            return false;
        }
        let is_seg_job = matches!(kind, MeasureJobKind::SegLabels { .. });
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_w = Arc::clone(&cancel);
        let wakeup = self.wakeup.clone();
        let (tx, rx) = mpsc::channel();

        let worker = std::thread::spawn(move || {
            let res = run_measure_job(
                &reader,
                kind,
                spacing_um,
                unit_scale,
                &unit_symbol,
                &cancel_w,
            );
            let _ = tx.send(res);
            if let Some(cb) = wakeup {
                cb();
            }
        });
        self.pending_measure = Some(PendingMeasureJob {
            is_seg_job,
            cancel,
            rx,
            worker: Some(worker),
        });
        true
    }

    pub fn poll_measure(&mut self) -> Option<Result<Vec<MeasureRow>, AnnotationError>> {
        let ready = match self.pending_measure.as_ref() {
            None => return None,
            Some(job) => match job.rx.try_recv() {
                Ok(res) => Some(res),
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(AnnotationError::InvalidInput(
                    "measure worker stopped".into(),
                ))),
            },
        };
        if let Some(mut job) = self.pending_measure.take()
            && let Some(h) = job.worker.take()
        {
            let _ = h.join();
        }
        ready
    }

    pub fn cancel_measure_and_wait(&mut self) {
        if let Some(mut job) = self.pending_measure.take() {
            job.cancel.store(true, Ordering::Release);
            if let Some(h) = job.worker.take() {
                let _ = h.join();
            }
        }
    }

    pub fn cancel_seg_measure_and_wait(&mut self) {
        if self.is_seg_measure_running() {
            self.cancel_measure_and_wait();
        }
    }

    pub fn submit_live_profile(&mut self, mut req: LiveProfileRequest) {
        self.live_gen_counter = self.live_gen_counter.wrapping_add(1).max(1);
        req.generation = self.live_gen_counter;
        if self.live_worker.is_none() {
            self.live_worker = Some(LiveProfileWorker::spawn(self.wakeup.clone()));
        }
        if let Some(w) = self.live_worker.as_ref() {
            w.submit(req);
        }
    }

    pub fn poll_live_profile(&mut self) -> Option<Result<PlotData, AnnotationError>> {
        let res = self.live_worker.as_ref()?.poll()?;
        if let Ok(ref data) = res.1 {
            self.last_live_plot = Some(data.clone());
        }
        Some(res.1)
    }

    pub fn clear_live_plot(&mut self) {
        self.last_live_plot = None;
        if let Some(mut w) = self.live_worker.take() {
            w.stop_and_join();
        }
    }

    pub fn stop_all_and_join(&mut self) {
        self.cancel_measure_and_wait();
        self.clear_live_plot();
    }
}

fn run_measure_job(
    reader: &PackageReader,
    kind: MeasureJobKind,
    spacing_um: [f64; 3],
    unit_scale: f64,
    unit_symbol: &str,
    cancel: &AtomicBool,
) -> Result<Vec<MeasureRow>, AnnotationError> {
    let mut rows = Vec::new();
    match kind {
        MeasureJobKind::Rois {
            targets,
            intensity_channels,
            timepoints,
        } => {
            let mut cache = ProfileBrickCache::default();
            for &t in &timepoints {
                if cancel.load(Ordering::Acquire) {
                    return Err(AnnotationError::InvalidInput("measurement canceled".into()));
                }
                for (name, source, shape, pinned_t) in &targets {
                    if let Some(pt) = pinned_t
                        && *pt != t
                    {
                        continue;
                    }
                    let centroid = Some(shape.centroid());
                    for (ch_idx, ch_name) in &intensity_channels {
                        match *shape {
                            RoiShape::Line {
                                p0,
                                p1,
                                thickness_voxels,
                            } => {
                                let prof = sample_line_profile(
                                    reader,
                                    &mut cache,
                                    p0,
                                    p1,
                                    thickness_voxels,
                                    *ch_idx,
                                    t,
                                    spacing_um,
                                    unit_scale,
                                    LineSampleMode::Trilinear,
                                    cancel,
                                )?;
                                rows.push(MeasureRow::from_line_profile(
                                    name.clone(),
                                    source.clone(),
                                    ch_name.clone(),
                                    *ch_idx,
                                    t,
                                    unit_symbol.to_string(),
                                    centroid,
                                    &prof,
                                ));
                            }
                            RoiShape::Box { .. } | RoiShape::Ellipsoid { .. } => {
                                let m = measure_discrete_roi(
                                    reader, &mut cache, *shape, *ch_idx, t, spacing_um, unit_scale,
                                    cancel,
                                )?;
                                rows.push(MeasureRow::from_roi_measurement(
                                    name.clone(),
                                    source.clone(),
                                    ch_name.clone(),
                                    *ch_idx,
                                    t,
                                    unit_symbol.to_string(),
                                    centroid,
                                    &m,
                                ));
                            }
                        }
                    }
                }
            }
        }
        MeasureJobKind::SegLabels {
            seg_db_path,
            seg_channel_id,
            target_labels,
            label_names,
            intensity_channels,
            timepoints,
        } => {
            let ch_ids: Vec<u32> = intensity_channels.iter().map(|(id, _)| *id).collect();
            let raw = measure_seg_labels_readonly(
                &seg_db_path,
                seg_channel_id,
                target_labels.as_ref(),
                reader,
                &ch_ids,
                &timepoints,
                spacing_um,
                unit_scale,
                cancel,
            )?;
            for m in raw {
                let lbl_name = label_names
                    .iter()
                    .find(|(id, _)| *id == m.label_id)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| format!("Label {}", m.label_id));
                let ch_name = intensity_channels
                    .iter()
                    .find(|(id, _)| *id == m.channel)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| format!("Ch {}", m.channel + 1));
                rows.push(MeasureRow::from_seg_measurement(
                    lbl_name,
                    seg_channel_id,
                    ch_name,
                    unit_symbol.to_string(),
                    &m,
                ));
            }
        }
    }
    Ok(rows)
}
