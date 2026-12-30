use crate::import_state::{ImportWizardState, parse_f64_list, parse_seed_list};
use crossbeam_channel::{Receiver, TryRecvError, unbounded};
use m4d_format::GlassReference;
use m4d_packaging::{
    BackgroundMaskConfig, ChannelSourceKind, PackagingError, SourceDataset, detect_glass_reference,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

#[derive(Debug, Clone)]
pub(crate) struct GlassMaskFingerprint {
    effective_spacing_um: Option<[f64; 3]>,
    owner_source_paths: Vec<PathBuf>,
    mask_values_bits: Vec<u64>,
    mask_seeds: Vec<[u32; 3]>,
    remove_nonfinite: bool,
    dilation_radius: u32,
}

impl PartialEq for GlassMaskFingerprint {
    fn eq(&self, other: &Self) -> bool {
        spacing_approx_eq(self.effective_spacing_um, other.effective_spacing_um)
            && self.owner_source_paths == other.owner_source_paths
            && self.mask_values_bits == other.mask_values_bits
            && self.mask_seeds == other.mask_seeds
            && self.remove_nonfinite == other.remove_nonfinite
            && self.dilation_radius == other.dilation_radius
    }
}

fn spacing_approx_eq(a: Option<[f64; 3]>, b: Option<[f64; 3]>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(va), Some(vb)) => (0..3).all(|i| {
            let scale = va[i].abs().max(vb[i].abs()).max(1e-12);
            (va[i] - vb[i]).abs() <= scale * 1e-9
        }),
        _ => false,
    }
}

fn canonical_f64_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0f64.to_bits()
    } else {
        v.to_bits()
    }
}

pub(crate) struct RunningGlassDetect {
    pub(crate) cancel: Arc<AtomicBool>,
    pub(crate) done_rx: Receiver<Result<Option<GlassReference>, String>>,
    pub(crate) worker: Option<JoinHandle<()>>,
    pub(crate) fingerprint: GlassMaskFingerprint,
}

pub fn format_glass_reference(gr: GlassReference) -> String {
    let angle = format_angle_deg(gr.angle_deg);
    if gr.flip_z {
        format!("{} · {angle}° · Flip Z", gr.axis.label())
    } else {
        format!("{} · {angle}°", gr.axis.label())
    }
}

fn format_angle_deg(deg: f64) -> String {
    let rounded = (deg * 100.0).round() / 100.0;
    let clean = if rounded == 0.0 { 0.0 } else { rounded };
    let s = format!("{clean:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

impl ImportWizardState {
    pub fn is_detecting_glass(&self) -> bool {
        self.glass_detect_running.is_some()
    }

    pub fn effective_spacing_um(&self) -> Option<[f64; 3]> {
        if self.spacing_known {
            let f = self.spacing_unit.micrometers_per_unit();
            Some([
                self.spacing_xyz[0] * f,
                self.spacing_xyz[1] * f,
                self.spacing_xyz[2] * f,
            ])
        } else {
            self.channels
                .iter()
                .filter(|r| !r.source_paths.is_empty())
                .find_map(|r| {
                    r.inspection
                        .as_ref()
                        .and_then(|i| i.voxel_spacing_micrometers)
                })
        }
    }

    pub fn first_intensity_mask_owner(&self) -> Option<usize> {
        if let Some(owner) = self.shared_bg_owner() {
            return self.channels[owner].inspection.is_some().then_some(owner);
        }
        self.channels.iter().position(|r| {
            r.kind == ChannelSourceKind::Intensity
                && !r.source_paths.is_empty()
                && r.inspection.is_some()
        })
    }

    pub(crate) fn build_channel_bg_mask(&self, idx: usize) -> BackgroundMaskConfig {
        let Some(row) = self.channels.get(idx) else {
            return BackgroundMaskConfig::default();
        };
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
    }

    pub(crate) fn current_glass_fingerprint(&self) -> Option<GlassMaskFingerprint> {
        let owner_idx = self.first_intensity_mask_owner()?;
        let row = &self.channels[owner_idx];
        let bg = self.build_channel_bg_mask(owner_idx);
        let mut mask_values_bits: Vec<u64> = bg
            .values
            .into_iter()
            .filter(|v| v.is_finite())
            .map(canonical_f64_bits)
            .collect();
        mask_values_bits.sort_unstable();
        mask_values_bits.dedup();
        Some(GlassMaskFingerprint {
            effective_spacing_um: self.effective_spacing_um(),
            owner_source_paths: row.source_paths.clone(),
            mask_values_bits,
            mask_seeds: bg.seeds,
            remove_nonfinite: bg.remove_nonfinite,
            dilation_radius: bg.dilation_radius,
        })
    }

    pub fn can_auto_detect_glass(&self) -> bool {
        if self.is_detecting_glass() || self.running.is_some() || self.pending_warnings.is_some() {
            return false;
        }
        let Some(owner_idx) = self.first_intensity_mask_owner() else {
            return false;
        };
        self.build_channel_bg_mask(owner_idx).is_active()
    }

    pub fn start_glass_detect(&mut self) {
        if !self.can_auto_detect_glass() {
            return;
        }
        let Some(owner_idx) = self.first_intensity_mask_owner() else {
            return;
        };
        let Some(fingerprint) = self.current_glass_fingerprint() else {
            return;
        };
        let paths = self.channels[owner_idx].source_paths.clone();
        let bg_cfg = self.build_channel_bg_mask(owner_idx);
        let spacing_um = self.effective_spacing_um();

        self.glass_detect_error = None;
        self.glass_error_fingerprint = None;
        self.cancel_glass_detect();

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let (tx, rx) = unbounded();
        let wakeup = self.wakeup_clone();
        let worker = std::thread::spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let (ds, _) = SourceDataset::open_paths(&paths)?;
                detect_glass_reference(&ds, 0, &bg_cfg, spacing_um, &cancel_bg)
            }));
            match outcome {
                Ok(Ok(found)) => {
                    let _ = tx.send(Ok(found));
                }
                Ok(Err(PackagingError::Cancelled)) => {}
                Ok(Err(err)) => {
                    let _ = tx.send(Err(err.to_string()));
                }
                Err(_) => {
                    let _ = tx.send(Err("Glass angle detection panicked".to_string()));
                }
            }
            if let Some(cb) = wakeup {
                cb();
            }
        });
        self.glass_detect_running = Some(RunningGlassDetect {
            cancel,
            done_rx: rx,
            worker: Some(worker),
            fingerprint,
        });
    }

    pub fn cancel_glass_detect(&mut self) {
        if let Some(mut run) = self.glass_detect_running.take() {
            run.cancel.store(true, Ordering::SeqCst);
            if let Some(handle) = run.worker.take() {
                self.retired_glass_workers.push(handle);
            }
        }
        self.prune_retired_glass_workers();
    }

    pub(crate) fn prune_retired_glass_workers(&mut self) {
        let mut remaining = Vec::new();
        for handle in self.retired_glass_workers.drain(..) {
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                remaining.push(handle);
            }
        }
        self.retired_glass_workers = remaining;
    }

    pub(crate) fn join_all_glass_workers(&mut self) {
        if let Some(mut run) = self.glass_detect_running.take() {
            run.cancel.store(true, Ordering::SeqCst);
            if let Some(handle) = run.worker.take() {
                let _ = handle.join();
            }
        }
        for handle in self.retired_glass_workers.drain(..) {
            let _ = handle.join();
        }
    }

    pub fn set_manual_glass_reference(&mut self, next: Option<GlassReference>) {
        self.cancel_glass_detect();
        self.glass_reference = next.map(GlassReference::normalized);
        self.glass_auto_detected = false;
        self.glass_auto_fingerprint = None;
        self.glass_detect_error = None;
        self.glass_error_fingerprint = None;
    }

    pub fn sync_glass_auto_invalidation(&mut self) -> bool {
        let cur = self.current_glass_fingerprint();
        let mut changed = false;
        if let Some(ref run) = self.glass_detect_running
            && cur.as_ref() != Some(&run.fingerprint)
        {
            self.cancel_glass_detect();
            changed = true;
        }
        if self.glass_auto_detected && self.glass_auto_fingerprint != cur {
            self.glass_reference = None;
            self.glass_auto_detected = false;
            self.glass_auto_fingerprint = None;
            changed = true;
        }
        if self.glass_detect_error.is_some() && self.glass_error_fingerprint != cur {
            self.glass_detect_error = None;
            self.glass_error_fingerprint = None;
            changed = true;
        }
        changed
    }

    pub(crate) fn poll_glass_detect(&mut self) -> bool {
        self.prune_retired_glass_workers();
        let mut changed = self.sync_glass_auto_invalidation();
        let Some(run) = self.glass_detect_running.as_mut() else {
            return changed;
        };
        match run.done_rx.try_recv() {
            Ok(res) => {
                let mut finished = self.glass_detect_running.take().unwrap();
                if let Some(handle) = finished.worker.take() {
                    let _ = handle.join();
                }
                let cur = self.current_glass_fingerprint();
                if cur.as_ref() == Some(&finished.fingerprint) {
                    match res {
                        Ok(Some(gr)) => {
                            self.glass_reference = Some(gr.normalized());
                            self.glass_auto_detected = true;
                            self.glass_auto_fingerprint = Some(finished.fingerprint);
                            self.glass_detect_error = None;
                            self.glass_error_fingerprint = None;
                        }
                        Ok(None) => {
                            self.glass_auto_detected = false;
                            self.glass_auto_fingerprint = None;
                            self.glass_detect_error =
                                Some("No tilted glass boundary detected in mask".to_string());
                            self.glass_error_fingerprint = Some(finished.fingerprint);
                        }
                        Err(msg) => {
                            self.glass_detect_error = Some(msg);
                            self.glass_error_fingerprint = Some(finished.fingerprint);
                        }
                    }
                }
                changed = true;
            }
            Err(TryRecvError::Disconnected) => {
                let mut finished = self.glass_detect_running.take().unwrap();
                if let Some(handle) = finished.worker.take() {
                    let _ = handle.join();
                }
                let cur = self.current_glass_fingerprint();
                if !finished.cancel.load(Ordering::Relaxed)
                    && cur.as_ref() == Some(&finished.fingerprint)
                {
                    self.glass_detect_error =
                        Some("Glass angle detection failed unexpectedly".to_string());
                    self.glass_error_fingerprint = Some(finished.fingerprint);
                }
                changed = true;
            }
            Err(TryRecvError::Empty) => {}
        }
        changed
    }
}
