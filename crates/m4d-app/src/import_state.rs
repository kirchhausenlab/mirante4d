use crossbeam_channel::{Receiver, TryRecvError, unbounded};
use m4d_format::{IntensityType, PhysicalUnit};
use m4d_packaging::{
    BackgroundMaskConfig, ChannelSourceConfig, ChannelSourceKind, DetectedPaddingCandidate,
    PackagingConfig, PackagingOutput, PackagingPhase, PackagingProgress, PackagingWarning,
    ResolvedSeed, SourceDataset, SourceInspection, detect_border_padding, run_packaging,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

pub struct PreflightChannelRow {
    pub id: u64,
    pub source_path: Option<PathBuf>,
    pub inspection: Option<SourceInspection>,
    pub inspect_error: Option<String>,
    pub label: String,
    pub kind: ChannelSourceKind,
    pub repeat_across_time: bool,
    pub detected_padding: Vec<(DetectedPaddingCandidate, bool)>,
    pub bg_values_text: String,
    pub bg_seeds_text: String,
    pub resolved_seeds: Vec<ResolvedSeed>,
    pub seed_error: Option<String>,
    pub bg_dilation: u32,
    pub bg_share: bool,
}

impl PreflightChannelRow {
    pub fn with_id(id: u64) -> Self {
        Self {
            id,
            source_path: None,
            inspection: None,
            inspect_error: None,
            label: String::new(),
            kind: ChannelSourceKind::Intensity,
            repeat_across_time: false,
            detected_padding: Vec::new(),
            bg_values_text: String::new(),
            bg_seeds_text: String::new(),
            resolved_seeds: Vec::new(),
            seed_error: None,
            bg_dilation: 0,
            bg_share: false,
        }
    }
}

impl Default for PreflightChannelRow {
    fn default() -> Self {
        Self::with_id(0)
    }
}

#[derive(Clone)]
pub struct PendingImportWarnings {
    pub path: PathBuf,
    pub warnings: Vec<PackagingWarning>,
    pub overwrote_existing: bool,
}

pub struct RunningImport {
    pub cancel: Arc<AtomicBool>,
    pub progress_rx: Receiver<PackagingProgress>,
    pub done_rx: Receiver<Result<PackagingOutput, String>>,
    pub last_progress: Option<PackagingProgress>,
    pub worker: Option<JoinHandle<()>>,
    pub overwrote_existing: bool,
}

pub struct ImportWizardState {
    pub open: bool,
    pub dataset_name: String,
    pub dataset_description: String,
    pub channels: Vec<PreflightChannelRow>,
    next_row_id: u64,
    pub target_intensity: IntensityType,
    pub spacing_unit: PhysicalUnit,
    pub spacing_xyz: [f64; 3],
    pub spacing_known: bool,
    pub package_file_name: String,
    pub destination_dir: Option<PathBuf>,
    pub confirm_overwrite: bool,
    pub running: Option<RunningImport>,
    pub pending_warnings: Option<PendingImportWarnings>,
    pub finished_path: Option<PathBuf>,
    pub error: Option<String>,
    wakeup: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Drop for ImportWizardState {
    fn drop(&mut self) {
        self.cancel_and_wait();
    }
}

impl Default for ImportWizardState {
    fn default() -> Self {
        Self {
            open: false,
            dataset_name: String::new(),
            dataset_description: String::new(),
            channels: vec![PreflightChannelRow::with_id(1)],
            next_row_id: 2,
            target_intensity: IntensityType::U16,
            spacing_unit: PhysicalUnit::Micrometer,
            spacing_xyz: [1.0, 1.0, 1.0],
            spacing_known: false,
            package_file_name: String::new(),
            destination_dir: None,
            confirm_overwrite: false,
            running: None,
            pending_warnings: None,
            finished_path: None,
            error: None,
            wakeup: None,
        }
    }
}

impl ImportWizardState {
    pub fn set_wakeup(&mut self, wakeup: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.wakeup = wakeup;
    }

    pub fn add_channel(&mut self) {
        let id = self.next_row_id;
        self.next_row_id = self.next_row_id.wrapping_add(1).max(1);
        self.channels.push(PreflightChannelRow::with_id(id));
    }

    pub fn shared_bg_owner(&self) -> Option<usize> {
        self.channels.iter().position(|c| {
            c.kind == ChannelSourceKind::Intensity && c.bg_share && c.source_path.is_some()
        })
    }

    pub fn set_channel_source_by_id(&mut self, row_id: u64, path: PathBuf) {
        if self.running.is_some() || self.pending_warnings.is_some() {
            return;
        }
        if let Some(idx) = self.channels.iter().position(|r| r.id == row_id) {
            self.set_channel_source(idx, path);
        }
    }

    pub fn decline_pending_warnings(&mut self) {
        if let Some(pw) = self.pending_warnings.take()
            && !pw.overwrote_existing
        {
            let _ = std::fs::remove_dir_all(&pw.path);
        }
    }

    pub fn set_channel_source(&mut self, index: usize, path: PathBuf) {
        if index >= self.channels.len() || self.running.is_some() || self.pending_warnings.is_some()
        {
            return;
        }
        self.error = None;
        self.finished_path = None;
        match SourceDataset::open(&path) {
            Ok((ds, insp)) => {
                if self.dataset_name.trim().is_empty() {
                    let stem = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "Dataset".to_string());
                    self.dataset_name = stem.clone();
                    if self.package_file_name.trim().is_empty() {
                        self.package_file_name = format!("{stem}.m4d");
                        self.confirm_overwrite = false;
                    }
                }
                if self.destination_dir.is_none() {
                    self.destination_dir = path.parent().map(PathBuf::from);
                    self.confirm_overwrite = false;
                }
                if !self.spacing_known
                    && let Some(sp_um) = insp.voxel_spacing_micrometers
                {
                    let u = insp
                        .preferred_physical_unit
                        .unwrap_or(PhysicalUnit::Micrometer);
                    let f = 1.0 / u.micrometers_per_unit();
                    self.spacing_unit = u;
                    self.spacing_xyz = [sp_um[0] * f, sp_um[1] * f, sp_um[2] * f];
                    self.spacing_known = true;
                }
                let row = &mut self.channels[index];
                if row.label.trim().is_empty() {
                    row.label = insp
                        .channels
                        .first()
                        .map(|c| c.label.clone())
                        .unwrap_or_else(|| format!("Channel {}", index + 1));
                }
                let detected_padding = if row.kind == ChannelSourceKind::Intensity {
                    let ch_indices: Vec<u32> = (0..insp.channels.len() as u32).collect();
                    detect_border_padding(&ds, &ch_indices)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|c| (c, true))
                        .collect()
                } else {
                    Vec::new()
                };
                row.source_path = Some(path);
                row.inspection = Some(insp);
                row.inspect_error = None;
                row.detected_padding = detected_padding;
                row.resolved_seeds.clear();
                row.seed_error = None;
            }
            Err(err) => {
                let row = &mut self.channels[index];
                row.source_path = Some(path);
                row.inspection = None;
                row.detected_padding.clear();
                row.resolved_seeds.clear();
                row.seed_error = None;
                row.inspect_error = Some(err.to_string());
            }
        }
    }

    pub fn clear_channel_source(&mut self, index: usize) {
        let Some(row) = self.channels.get_mut(index) else {
            return;
        };
        row.source_path = None;
        row.inspection = None;
        row.inspect_error = None;
        row.detected_padding.clear();
        row.resolved_seeds.clear();
        row.seed_error = None;
        row.bg_values_text.clear();
        row.bg_seeds_text.clear();
        row.bg_dilation = 0;
        row.bg_share = false;
        row.repeat_across_time = false;
    }

    pub fn set_channel_kind(&mut self, index: usize, kind: ChannelSourceKind) {
        let Some(row) = self.channels.get_mut(index) else {
            return;
        };
        if row.kind == kind {
            return;
        }
        row.kind = kind;
        match kind {
            ChannelSourceKind::Intensity => {
                if row.detected_padding.is_empty()
                    && let Some(ref insp) = row.inspection
                    && let Some(ref p) = row.source_path
                    && let Ok((ds, _)) = SourceDataset::open(p)
                {
                    let ch_indices: Vec<u32> = (0..insp.channels.len() as u32).collect();
                    row.detected_padding = detect_border_padding(&ds, &ch_indices)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|c| (c, true))
                        .collect();
                }
            }
            ChannelSourceKind::Segmentation => {
                row.detected_padding.clear();
                row.bg_share = false;
            }
        }
    }

    pub fn set_destination_dir(&mut self, dir: PathBuf) {
        if self.running.is_some() || self.pending_warnings.is_some() {
            return;
        }
        if self.destination_dir.as_ref() != Some(&dir) {
            self.destination_dir = Some(dir);
            self.confirm_overwrite = false;
        }
    }

    pub fn resolved_destination(&self) -> Option<PathBuf> {
        let dir = self.destination_dir.as_ref()?;
        let raw = self.package_file_name.trim();
        if raw.is_empty() {
            return None;
        }
        let name = if raw.ends_with(".m4d") {
            raw.to_string()
        } else {
            format!("{raw}.m4d")
        };
        Some(dir.join(name))
    }

    pub fn poll(&mut self) -> bool {
        let Some(run) = self.running.as_mut() else {
            return false;
        };
        while let Ok(p) = run.progress_rx.try_recv() {
            run.last_progress = Some(p);
        }
        let mut finished_now = false;
        match run.done_rx.try_recv() {
            Ok(done) => {
                finished_now = true;
                let mut finished = self.running.take().unwrap();
                if let Some(handle) = finished.worker.take() {
                    let _ = handle.join();
                }
                match done {
                    Ok(out) => {
                        if out.warnings.is_empty() {
                            self.finished_path = Some(out.destination_path);
                        } else {
                            self.pending_warnings = Some(PendingImportWarnings {
                                path: out.destination_path,
                                warnings: out.warnings,
                                overwrote_existing: finished.overwrote_existing,
                            });
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            }
            Err(TryRecvError::Disconnected) => {
                finished_now = true;
                let mut finished = self.running.take().unwrap();
                if let Some(handle) = finished.worker.take() {
                    let _ = handle.join();
                }
                self.error = Some("Packaging worker terminated unexpectedly".to_string());
            }
            Err(TryRecvError::Empty) => {}
        }
        finished_now
    }

    pub fn cancel_and_wait(&mut self) {
        if let Some(mut run) = self.running.take() {
            run.cancel.store(true, Ordering::SeqCst);
            if let Some(handle) = run.worker.take() {
                let _ = handle.join();
            }
            self.error = None;
        }
    }

    pub fn start(&mut self) {
        if self.running.is_some() || self.pending_warnings.is_some() {
            return;
        }
        let Some(dest) = self.resolved_destination() else {
            self.error = Some("Destination path is required".to_string());
            return;
        };
        let shared_owner = self.shared_bg_owner();
        let mut ch_cfgs = Vec::new();
        for (idx, row) in self.channels.iter().enumerate() {
            let Some(ref path) = row.source_path else {
                continue;
            };
            let bg = if row.kind == ChannelSourceKind::Intensity
                && shared_owner.is_none_or(|owner| owner == idx)
            {
                let mut values: Vec<f64> = row
                    .detected_padding
                    .iter()
                    .filter(|(c, checked)| *checked && !c.is_nonfinite)
                    .map(|(c, _)| c.value)
                    .collect();
                values.extend(parse_f64_list(&row.bg_values_text));
                let remove_nonfinite = row
                    .detected_padding
                    .iter()
                    .any(|(c, checked)| *checked && c.is_nonfinite);
                let seeds = parse_seed_list(&row.bg_seeds_text);
                BackgroundMaskConfig {
                    values,
                    seeds,
                    remove_nonfinite,
                    dilation_radius: row.bg_dilation,
                    share_with_other_channels: row.bg_share,
                }
            } else {
                BackgroundMaskConfig::default()
            };
            ch_cfgs.push(ChannelSourceConfig {
                source_path: path.clone(),
                label: row.label.clone(),
                kind: row.kind,
                repeat_across_time: row.repeat_across_time,
                background: bg,
            });
        }
        if ch_cfgs.is_empty() {
            self.error = Some("Add at least one channel source".to_string());
            return;
        }
        let overwrote_existing = self.confirm_overwrite && std::fs::symlink_metadata(&dest).is_ok();
        let mut cfg = PackagingConfig::default_for(ch_cfgs[0].source_path.clone(), dest);
        cfg.channels = ch_cfgs;
        cfg.dataset_name = self.dataset_name.trim().to_string();
        cfg.dataset_description = self.dataset_description.clone();
        cfg.target_intensity = self.target_intensity;
        if self.spacing_known {
            let f = self.spacing_unit.micrometers_per_unit();
            cfg.voxel_spacing_micrometers = Some([
                self.spacing_xyz[0] * f,
                self.spacing_xyz[1] * f,
                self.spacing_xyz[2] * f,
            ]);
            cfg.preferred_physical_unit = Some(self.spacing_unit);
        }
        cfg.overwrite = self.confirm_overwrite;
        self.confirm_overwrite = false;

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let (ptx, prx) = unbounded();
        let (dtx, drx) = unbounded();
        let wakeup = self.wakeup.clone();
        let worker = std::thread::spawn(move || {
            let res = run_packaging(&cfg, &cancel_bg, Some(&ptx)).map_err(|e| e.to_string());
            let _ = dtx.send(res);
            if let Some(cb) = wakeup {
                cb();
            }
        });
        self.error = None;
        self.finished_path = None;
        self.pending_warnings = None;
        self.running = Some(RunningImport {
            cancel,
            progress_rx: prx,
            done_rx: drx,
            last_progress: None,
            worker: Some(worker),
            overwrote_existing,
        });
    }
}

pub enum ImportUiAction {
    PickChannelFile(u64),
    PickChannelFolder(u64),
    PickDestinationDir,
    OpenPackaged(PathBuf),
    ToggleTheme,
    Close,
}

pub(crate) fn phase_label(phase: PackagingPhase) -> &'static str {
    match phase {
        PackagingPhase::Inspecting => "Inspecting sources",
        PackagingPhase::Calibrating => "Scanning intensity range",
        PackagingPhase::Building => "Encoding bricks",
        PackagingPhase::Finalizing => "Finalizing package",
        PackagingPhase::Done => "Done",
    }
}

pub(crate) fn parse_f64_list(s: &str) -> Vec<f64> {
    s.split(|c: char| c == ',' || c == ';' || c.is_whitespace())
        .filter_map(|tok| tok.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
        .collect()
}

pub(crate) fn parse_seed_list(s: &str) -> Vec<[u32; 3]> {
    let mut out = Vec::new();
    for entry in s.split(';') {
        let nums: Vec<u32> = entry
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter_map(|tok| tok.trim().parse::<u32>().ok())
            .collect();
        if nums.len() == 3 {
            out.push([nums[0], nums[1], nums[2]]);
        }
    }
    out
}
