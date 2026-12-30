use crate::import_glass::{GlassMaskFingerprint, RunningGlassDetect};
use crossbeam_channel::{Receiver, TryRecvError, unbounded};
use m4d_format::{
    GlassReference, IntensityType, PhysicalUnit, TempPackageGuard, sanitize_package_file_name,
    validate_package_file_name,
};
use m4d_packaging::{
    BackgroundMaskConfig, ChannelSourceConfig, ChannelSourceKind, DetectedPaddingCandidate,
    PackagingConfig, PackagingOutput, PackagingPhase, PackagingProgress, PackagingWarning,
    ResolvedSeed, SourceDataset, SourceInspection, detect_border_padding, natural_path_cmp,
    run_packaging,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DestinationMode {
    #[default]
    Temporary,
    Saved,
}

pub struct PreflightChannelRow {
    pub id: u64,
    pub source_paths: Vec<PathBuf>,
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
            source_paths: Vec::new(),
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

pub struct PendingImportWarnings {
    pub path: PathBuf,
    pub warnings: Vec<PackagingWarning>,
    pub overwrote_existing: bool,
    pub temp_guard: Option<TempPackageGuard>,
    pub suggested_save_dir: Option<PathBuf>,
}

pub struct FinishedImport {
    pub path: PathBuf,
    pub temp_guard: Option<TempPackageGuard>,
    pub suggested_save_dir: Option<PathBuf>,
    pub auto_open: bool,
}

pub struct RunningImport {
    pub cancel: Arc<AtomicBool>,
    pub progress_rx: Receiver<PackagingProgress>,
    pub done_rx: Receiver<Result<PackagingOutput, String>>,
    pub last_progress: Option<PackagingProgress>,
    pub worker: Option<JoinHandle<()>>,
    pub overwrote_existing: bool,
    pub temp_guard: Option<TempPackageGuard>,
    pub suggested_save_dir: Option<PathBuf>,
}

pub struct ImportWizardState {
    pub open: bool,
    pub destination_mode: DestinationMode,
    pub dataset_name: String,
    pub dataset_description: String,
    pub channels: Vec<PreflightChannelRow>,
    next_row_id: u64,
    pub target_intensity: IntensityType,
    pub spacing_unit: PhysicalUnit,
    pub spacing_xyz: [f64; 3],
    pub spacing_known: bool,
    pub glass_reference: Option<GlassReference>,
    pub glass_auto_detected: bool,
    pub glass_detect_error: Option<String>,
    pub(crate) glass_auto_fingerprint: Option<GlassMaskFingerprint>,
    pub(crate) glass_error_fingerprint: Option<GlassMaskFingerprint>,
    pub(crate) glass_detect_running: Option<RunningGlassDetect>,
    pub(crate) retired_glass_workers: Vec<JoinHandle<()>>,
    pub package_file_name: String,
    pub destination_dir: Option<PathBuf>,
    pub confirmed_overwrite_path: Option<PathBuf>,
    pub running: Option<RunningImport>,
    pub pending_warnings: Option<PendingImportWarnings>,
    pub finished: Option<FinishedImport>,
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
            destination_mode: DestinationMode::Temporary,
            dataset_name: String::new(),
            dataset_description: String::new(),
            channels: vec![PreflightChannelRow::with_id(1)],
            next_row_id: 2,
            target_intensity: IntensityType::U16,
            spacing_unit: PhysicalUnit::Micrometer,
            spacing_xyz: [1.0, 1.0, 1.0],
            spacing_known: false,
            glass_reference: None,
            glass_auto_detected: false,
            glass_detect_error: None,
            glass_auto_fingerprint: None,
            glass_error_fingerprint: None,
            glass_detect_running: None,
            retired_glass_workers: Vec::new(),
            package_file_name: String::new(),
            destination_dir: None,
            confirmed_overwrite_path: None,
            running: None,
            pending_warnings: None,
            finished: None,
            error: None,
            wakeup: None,
        }
    }
}

impl ImportWizardState {
    pub fn set_wakeup(&mut self, wakeup: Option<Arc<dyn Fn() + Send + Sync>>) {
        self.wakeup = wakeup;
    }

    pub(crate) fn wakeup_clone(&self) -> Option<Arc<dyn Fn() + Send + Sync>> {
        self.wakeup.clone()
    }

    pub fn add_channel(&mut self) {
        let id = self.next_row_id;
        self.next_row_id = self.next_row_id.wrapping_add(1).max(1);
        self.channels.push(PreflightChannelRow::with_id(id));
    }

    pub fn shared_bg_owner(&self) -> Option<usize> {
        self.channels.iter().position(|c| {
            c.kind == ChannelSourceKind::Intensity && c.bg_share && !c.source_paths.is_empty()
        })
    }

    pub fn set_channel_sources_by_id(&mut self, row_id: u64, paths: Vec<PathBuf>) {
        if self.running.is_some() || self.pending_warnings.is_some() {
            return;
        }
        if let Some(idx) = self.channels.iter().position(|r| r.id == row_id) {
            self.set_channel_sources(idx, paths);
        }
    }

    pub fn decline_pending_warnings(&mut self) {
        if let Some(pw) = self.pending_warnings.take()
            && pw.temp_guard.is_none()
            && !pw.overwrote_existing
        {
            let _ = std::fs::remove_dir_all(&pw.path);
        }
    }

    pub fn set_channel_sources(&mut self, index: usize, paths: Vec<PathBuf>) {
        if index >= self.channels.len()
            || paths.is_empty()
            || self.running.is_some()
            || self.pending_warnings.is_some()
        {
            return;
        }
        let mut sorted = paths;
        sorted.sort_by(|a, b| natural_path_cmp(a, b));
        let mut seen = HashSet::with_capacity(sorted.len());
        let mut paths = Vec::with_capacity(sorted.len());
        for p in sorted {
            let key = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if seen.insert(key) {
                paths.push(p);
            }
        }
        self.error = None;
        self.finished = None;
        match SourceDataset::open_paths(&paths) {
            Ok((ds, insp)) => {
                if self.destination_dir.is_none()
                    && let Some(parent) = paths[0].parent().filter(|p| !p.as_os_str().is_empty())
                {
                    self.destination_dir = Some(parent.to_path_buf());
                    self.confirmed_overwrite_path = None;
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
                row.source_paths = paths;
                row.inspection = Some(insp);
                row.inspect_error = None;
                row.detected_padding = detected_padding;
                row.resolved_seeds.clear();
                row.seed_error = None;
            }
            Err(err) => {
                let row = &mut self.channels[index];
                row.source_paths = paths;
                row.inspection = None;
                row.detected_padding.clear();
                row.resolved_seeds.clear();
                row.seed_error = None;
                row.inspect_error = Some(err.to_string());
            }
        }
        self.sync_glass_auto_invalidation();
    }

    pub fn clear_channel_source(&mut self, index: usize) {
        let Some(row) = self.channels.get_mut(index) else {
            return;
        };
        row.source_paths.clear();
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
        self.sync_glass_auto_invalidation();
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
                    && !row.source_paths.is_empty()
                    && let Ok((ds, _)) = SourceDataset::open_paths(&row.source_paths)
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
        self.sync_glass_auto_invalidation();
    }

    pub fn set_destination_mode(&mut self, mode: DestinationMode) {
        if self.running.is_some() || self.pending_warnings.is_some() {
            return;
        }
        if self.destination_mode != mode {
            self.destination_mode = mode;
            self.confirmed_overwrite_path = None;
            if mode == DestinationMode::Saved && self.destination_dir.is_none() {
                self.destination_dir = self.first_source_parent();
            }
        }
    }

    pub fn set_destination_dir(&mut self, dir: PathBuf) {
        if self.running.is_some() || self.pending_warnings.is_some() {
            return;
        }
        if self.destination_dir.as_ref() != Some(&dir) {
            self.destination_dir = Some(dir);
            self.confirmed_overwrite_path = None;
        }
    }

    pub fn first_source_parent(&self) -> Option<PathBuf> {
        self.channels
            .iter()
            .filter(|c| c.inspection.is_some())
            .chain(self.channels.iter())
            .find_map(|c| c.source_paths.first().map(PathBuf::as_path))
            .and_then(|p| p.parent())
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
    }

    pub fn placeholder_dataset_name(&self) -> String {
        self.channels
            .iter()
            .filter(|c| c.inspection.is_some())
            .chain(self.channels.iter())
            .find_map(|c| derive_sources_name(&c.source_paths))
            .unwrap_or_else(|| "Untitled dataset".to_string())
    }

    pub fn effective_dataset_name(&self) -> String {
        let trimmed = self.dataset_name.trim();
        if !trimmed.is_empty() {
            trimmed.to_string()
        } else {
            self.placeholder_dataset_name()
        }
    }

    pub fn placeholder_package_file_name(&self) -> String {
        sanitize_package_file_name(&self.effective_dataset_name())
    }

    pub fn validated_saved_package_name(&self) -> Result<String, String> {
        let raw = self.package_file_name.trim();
        if raw.is_empty() {
            Ok(self.placeholder_package_file_name())
        } else {
            validate_package_file_name(raw).map_err(|e| e.to_string())
        }
    }

    pub fn resolved_destination(&self) -> Option<PathBuf> {
        if self.destination_mode == DestinationMode::Temporary {
            return None;
        }
        let dir = self.destination_dir.as_ref()?;
        let name = self.validated_saved_package_name().ok()?;
        Some(dir.join(name))
    }

    pub fn is_overwrite_confirmed(&self, dest: &Path) -> bool {
        self.confirmed_overwrite_path.as_deref() == Some(dest)
    }

    pub fn set_overwrite_confirmed(&mut self, dest: &Path, confirmed: bool) {
        self.confirmed_overwrite_path = confirmed.then(|| dest.to_path_buf());
    }

    pub fn poll(&mut self) -> bool {
        let glass_changed = self.poll_glass_detect();
        let Some(run) = self.running.as_mut() else {
            return glass_changed;
        };
        while let Ok(p) = run.progress_rx.try_recv() {
            run.last_progress = Some(p);
        }
        let mut finished_now = glass_changed;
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
                            let auto_open = finished.temp_guard.is_some();
                            self.finished = Some(FinishedImport {
                                path: out.destination_path,
                                temp_guard: finished.temp_guard.take(),
                                suggested_save_dir: finished.suggested_save_dir.take(),
                                auto_open,
                            });
                        } else {
                            self.pending_warnings = Some(PendingImportWarnings {
                                path: out.destination_path,
                                warnings: out.warnings,
                                overwrote_existing: finished.overwrote_existing,
                                temp_guard: finished.temp_guard.take(),
                                suggested_save_dir: finished.suggested_save_dir.take(),
                            });
                        }
                    }
                    Err(e) => {
                        drop(finished.temp_guard.take());
                        self.error = Some(e);
                    }
                }
            }
            Err(TryRecvError::Disconnected) => {
                finished_now = true;
                let mut finished = self.running.take().unwrap();
                if let Some(handle) = finished.worker.take() {
                    let _ = handle.join();
                }
                drop(finished.temp_guard.take());
                self.error = Some("Packaging worker terminated unexpectedly".to_string());
            }
            Err(TryRecvError::Empty) => {}
        }
        finished_now
    }

    pub fn cancel_and_wait(&mut self) {
        self.join_all_glass_workers();
        if let Some(mut run) = self.running.take() {
            run.cancel.store(true, Ordering::SeqCst);
            if let Some(handle) = run.worker.take() {
                let _ = handle.join();
            }
            drop(run.temp_guard.take());
            self.error = None;
        }
    }

    pub fn start(&mut self) {
        if self.running.is_some() || self.pending_warnings.is_some() || self.is_detecting_glass() {
            return;
        }
        self.sync_glass_auto_invalidation();
        self.cancel_glass_detect();
        let shared_owner = self.shared_bg_owner();
        let mut ch_cfgs = Vec::new();
        for (idx, row) in self.channels.iter().enumerate() {
            if row.source_paths.is_empty() {
                continue;
            }
            let bg = if row.kind == ChannelSourceKind::Intensity
                && shared_owner.is_none_or(|owner| owner == idx)
            {
                self.build_channel_bg_mask(idx)
            } else {
                BackgroundMaskConfig::default()
            };
            ch_cfgs.push(ChannelSourceConfig {
                source_paths: row.source_paths.clone(),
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

        let dataset_name = self.effective_dataset_name();
        let suggested_save_dir = self.first_source_parent();
        let (dest, overwrite, overwrote_existing, temp_guard) = match self.destination_mode {
            DestinationMode::Temporary => {
                let hint = sanitize_package_file_name(&dataset_name);
                match TempPackageGuard::create(None, &hint) {
                    Ok(guard) => {
                        let p = guard.package_dir().to_path_buf();
                        (p, false, false, Some(guard))
                    }
                    Err(err) => {
                        self.error = Some(format!("Failed to create temporary storage: {err}"));
                        return;
                    }
                }
            }
            DestinationMode::Saved => {
                if let Err(err) = self.validated_saved_package_name() {
                    self.error = Some(err);
                    return;
                }
                let Some(dest) = self.resolved_destination() else {
                    self.error = Some("Destination directory is required".to_string());
                    return;
                };
                let confirmed = self.is_overwrite_confirmed(&dest);
                let existed = std::fs::symlink_metadata(&dest).is_ok();
                if existed && !confirmed {
                    self.error = Some("Confirm overwrite before replacing existing package".into());
                    return;
                }
                (dest, confirmed, confirmed && existed, None)
            }
        };

        let mut cfg = PackagingConfig::default_for(ch_cfgs[0].source_paths[0].clone(), dest);
        cfg.channels = ch_cfgs;
        cfg.dataset_name = dataset_name;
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
        cfg.glass_reference = self.glass_reference.map(GlassReference::normalized);
        cfg.overwrite = overwrite;
        self.confirmed_overwrite_path = None;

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
        self.finished = None;
        self.pending_warnings = None;
        self.running = Some(RunningImport {
            cancel,
            progress_rx: prx,
            done_rx: drx,
            last_progress: None,
            worker: Some(worker),
            overwrote_existing,
            temp_guard,
            suggested_save_dir,
        });
    }
}

pub enum ImportUiAction {
    PickChannelFiles(u64),
    PickChannelFolder(u64),
    PickDestinationDir,
    OpenPackaged(FinishedImport),
    Close,
}

pub(crate) fn derive_sources_name(paths: &[PathBuf]) -> Option<String> {
    match paths {
        [] => None,
        [single] => derive_source_name(single),
        many => {
            let stems: Vec<String> = many.iter().filter_map(|p| derive_source_name(p)).collect();
            if let Some(first) = stems.first() {
                let mut prefix_chars: Vec<char> = first.chars().collect();
                for s in &stems[1..] {
                    let matching = prefix_chars
                        .iter()
                        .zip(s.chars())
                        .take_while(|(a, b)| **a == *b)
                        .count();
                    prefix_chars.truncate(matching);
                }
                let mut candidate: String = prefix_chars.into_iter().collect();
                candidate = candidate
                    .trim_end_matches(|c: char| c.is_ascii_digit())
                    .to_string();
                let chars: Vec<char> = candidate.chars().collect();
                if chars.len() >= 2
                    && matches!(chars[chars.len() - 1], 't' | 'T' | 'z' | 'Z')
                    && matches!(chars[chars.len() - 2], '_' | '-' | '.' | ' ')
                {
                    candidate.pop();
                }
                let cleaned = candidate.trim_end_matches(['_', '-', '.', ' ']).trim();
                if cleaned.len() >= 2 {
                    return Some(cleaned.to_string());
                }
            }
            let shared_parent = many[0].parent().filter(|parent| {
                !parent.as_os_str().is_empty() && many.iter().all(|p| p.parent() == Some(*parent))
            });
            shared_parent
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| derive_source_name(&many[0]))
        }
    }
}

pub(crate) fn derive_source_name(path: &Path) -> Option<String> {
    let raw = if path.is_dir() {
        path.file_name()?.to_string_lossy().into_owned()
    } else {
        let stem = path.file_stem()?.to_string_lossy().into_owned();
        if let Some(stripped) = stem
            .strip_suffix(".ome")
            .or_else(|| stem.strip_suffix(".OME"))
        {
            stripped.to_string()
        } else {
            stem
        }
    };
    let trimmed = raw.trim().trim_matches('.');
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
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
