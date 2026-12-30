use crate::app::AppUi;
use crate::dialogs::DialogResult;
use crate::tabs::{PendingTabOp, TabConfirmModal, TabConfirmReason, TabContent, canonical_or_raw};
use crate::theme::{UiPalette, semibold_text};
use crate::tooltips::{tip_button, tip_button_enabled, tip_checkbox, tip_text_edit_singleline};
use crossbeam_channel::{Receiver, TryRecvError, unbounded};
use egui::RichText;
use m4d_format::{
    CopyOutcome, CopyProgress, RenameOutcome, copy_package_dir_atomic, sanitize_package_file_name,
    try_rename_package_dir, validate_package_file_name,
};
use m4d_render::GpuContext;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

pub(crate) struct SaveDatasetModal {
    pub modal_id: u64,
    pub tab_id: u64,
    pub dataset_name: String,
    pub package_file_name: String,
    pub destination_dir: Option<PathBuf>,
    pub confirmed_overwrite_path: Option<PathBuf>,
    pub error: Option<String>,
    pub after_save: Option<PendingTabOp>,
}

impl SaveDatasetModal {
    pub(crate) fn placeholder_package_file_name(&self) -> String {
        sanitize_package_file_name(&self.dataset_name)
    }

    pub(crate) fn validated_package_name(&self) -> Result<String, String> {
        let raw = self.package_file_name.trim();
        if raw.is_empty() {
            Ok(self.placeholder_package_file_name())
        } else {
            validate_package_file_name(raw).map_err(|e| e.to_string())
        }
    }

    pub(crate) fn resolved_destination(&self) -> Option<PathBuf> {
        let dir = self.destination_dir.as_ref()?;
        let name = self.validated_package_name().ok()?;
        Some(dir.join(name))
    }

    pub(crate) fn is_overwrite_confirmed(&self, dest: &Path) -> bool {
        self.confirmed_overwrite_path.as_deref() == Some(dest)
    }

    pub(crate) fn set_overwrite_confirmed(&mut self, dest: &Path, confirmed: bool) {
        self.confirmed_overwrite_path = confirmed.then(|| dest.to_path_buf());
    }
}

pub(crate) struct RunningDatasetSave {
    pub tab_id: u64,
    pub dataset_name: String,
    pub dest_path: PathBuf,
    pub after_save: Option<PendingTabOp>,
    pub cancel: Arc<AtomicBool>,
    pub progress_rx: Receiver<CopyProgress>,
    pub done_rx: Receiver<Result<CopyOutcome, String>>,
    pub last_progress: Option<CopyProgress>,
    pub worker: Option<JoinHandle<()>>,
}

impl RunningDatasetSave {
    pub(crate) fn cancel_and_wait(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RunningDatasetSave {
    fn drop(&mut self) {
        self.cancel_and_wait();
    }
}

enum SaveModalAction {
    PickDir,
    ConfirmSave,
    Cancel,
}

impl AppUi {
    pub(crate) fn open_save_dataset_modal(
        &mut self,
        tab_id: u64,
        after_save: Option<PendingTabOp>,
    ) {
        if self.running_dataset_save.is_some() {
            return;
        }
        let Some(idx) = self.find_tab_index_by_id(tab_id) else {
            return;
        };
        let (dataset_name, suggested_dir, is_temp) = match &self.tabs[idx].content {
            TabContent::ActiveDataset {
                dataset_name,
                temp_guard,
                suggested_save_dir,
                ..
            } => (
                dataset_name.clone(),
                suggested_save_dir.clone(),
                temp_guard.is_some(),
            ),
            TabContent::DormantDataset {
                parked,
                temp_guard,
                suggested_save_dir,
                ..
            } => (
                parked.dataset_name.clone(),
                suggested_save_dir.clone(),
                temp_guard.is_some(),
            ),
            TabContent::Start { .. } => return,
        };
        if !is_temp {
            return;
        }
        if idx == self.active_tab
            && let Some(session) = self.session.as_ref()
            && (session.annotations().is_seg_job_running()
                || session.annotations().has_active_seg_stroke())
        {
            self.status_error =
                Some("Wait for active segmentation edit to finish before saving dataset".into());
            return;
        }
        if self.vr.is_active() {
            self.exit_vr();
        }
        self.tab_confirm = None;
        let modal_id = self.next_save_modal_id;
        self.next_save_modal_id = self.next_save_modal_id.wrapping_add(1).max(1);
        let destination_dir = suggested_dir.or_else(|| self.config.last_directory.clone());
        let package_file_name = sanitize_package_file_name(&dataset_name);
        self.save_dataset_modal = Some(SaveDatasetModal {
            modal_id,
            tab_id,
            dataset_name,
            package_file_name,
            destination_dir,
            confirmed_overwrite_path: None,
            error: None,
            after_save,
        });
        self.needs_repaint = true;
    }

    pub(crate) fn show_dataset_save_overlays(
        &mut self,
        ctx: &egui::Context,
        gpu: &GpuContext,
        pal: &UiPalette,
    ) -> bool {
        if let Some(run) = self.running_dataset_save.as_ref() {
            let mut cancel_clicked = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            egui::Window::new("Saving dataset")
                .order(egui::Order::Foreground)
                .collapsible(false)
                .resizable(false)
                .min_width(360.0)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.label(
                        semibold_text(format!("Saving \"{}\"", run.dataset_name), 13.5)
                            .color(pal.text_primary),
                    );
                    ui.add_space(6.0);
                    let frac = run.last_progress.map_or(0.0, CopyProgress::fraction);
                    ui.add(egui::ProgressBar::new(frac).show_percentage());
                    if let Some(p) = run.last_progress {
                        ui.label(
                            RichText::new(format!(
                                "{} / {}",
                                format_bytes(p.copied_bytes),
                                format_bytes(p.total_bytes)
                            ))
                            .monospace()
                            .size(11.5)
                            .color(pal.text_secondary),
                        );
                    }
                    ui.add_space(8.0);
                    if tip_button(ui, "Cancel", "Cancel saving dataset").clicked() {
                        cancel_clicked = true;
                    }
                });
            if cancel_clicked {
                run.cancel.store(true, Ordering::Relaxed);
                self.needs_repaint = true;
            }
            return true;
        }

        let Some(modal_dest) = self
            .save_dataset_modal
            .as_ref()
            .and_then(SaveDatasetModal::resolved_destination)
        else {
            if self.save_dataset_modal.is_none() {
                return false;
            }
            return self.draw_save_dataset_modal_inner(ctx, gpu, pal, false);
        };
        let dest_open_in_tab = self.is_path_open_in_tabs(&modal_dest);
        self.draw_save_dataset_modal_inner(ctx, gpu, pal, dest_open_in_tab)
    }

    fn draw_save_dataset_modal_inner(
        &mut self,
        ctx: &egui::Context,
        gpu: &GpuContext,
        pal: &UiPalette,
        dest_open_in_tab: bool,
    ) -> bool {
        let Some(modal) = self.save_dataset_modal.as_mut() else {
            return false;
        };
        let mut act = if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            Some(SaveModalAction::Cancel)
        } else {
            None
        };

        egui::Window::new("Save dataset")
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .min_width(440.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let placeholder = modal.placeholder_package_file_name();
                ui.horizontal(|ui| {
                    ui.label("Package name");
                    tip_text_edit_singleline(
                        ui,
                        &mut modal.package_file_name,
                        |te| te.hint_text(&placeholder).desired_width(220.0),
                        "Output .m4d package directory name",
                    );
                    if tip_button(
                        ui,
                        "Choose directory...",
                        "Browse for the parent directory for the saved dataset",
                    )
                    .clicked()
                    {
                        act = Some(SaveModalAction::PickDir);
                    }
                });
                ui.add_space(4.0);

                let name_res = modal.validated_package_name();
                let resolved = modal.resolved_destination();
                let exists = resolved
                    .as_ref()
                    .is_some_and(|p| std::fs::symlink_metadata(p).is_ok());

                if let Err(ref err) = name_res {
                    ui.colored_label(pal.error, err);
                } else if let Some(ref p) = resolved {
                    ui.label(
                        RichText::new(p.display().to_string())
                            .size(11.5)
                            .color(pal.text_muted),
                    );
                    if dest_open_in_tab {
                        ui.colored_label(
                            pal.error,
                            "Cannot overwrite a dataset currently open in another tab",
                        );
                    } else if exists {
                        let mut confirmed = modal.is_overwrite_confirmed(p);
                        if tip_checkbox(
                            ui,
                            &mut confirmed,
                            format!("Confirm destructive overwrite of {}", p.display()),
                            "Confirm replacing the existing .m4d package at this path",
                        )
                        .changed()
                        {
                            modal.set_overwrite_confirmed(p, confirmed);
                        }
                    }
                } else {
                    ui.label(
                        RichText::new("Choose a destination directory")
                            .size(11.5)
                            .color(pal.text_muted),
                    );
                }

                if let Some(ref err) = modal.error {
                    ui.add_space(4.0);
                    ui.colored_label(pal.error, err);
                }

                let can_save = name_res.is_ok()
                    && resolved.as_ref().is_some_and(|p| {
                        !dest_open_in_tab && (!exists || modal.is_overwrite_confirmed(p))
                    });
                let (save_lbl, save_tip) = if exists {
                    (
                        "Overwrite & Save",
                        "Overwrite the existing package and save this dataset",
                    )
                } else {
                    ("Save", "Save this temporary dataset to disk")
                };

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if tip_button_enabled(ui, can_save, save_lbl, save_tip).clicked() {
                        act = Some(SaveModalAction::ConfirmSave);
                    }
                    if tip_button(ui, "Cancel", "Cancel saving dataset").clicked() {
                        act = Some(SaveModalAction::Cancel);
                    }
                });
            });

        match act {
            Some(SaveModalAction::PickDir) => {
                if let Some(m) = self.save_dataset_modal.as_ref() {
                    let modal_id = m.modal_id;
                    let start = m
                        .destination_dir
                        .as_deref()
                        .or(self.config.last_directory.as_deref());
                    self.dialogs.pick_folder_as(
                        "Save Dataset Directory",
                        start,
                        self.dialog_ch.tx.clone(),
                        Box::new(move |path| DialogResult::PickSaveDatasetDir { modal_id, path }),
                    );
                }
            }
            Some(SaveModalAction::ConfirmSave) => {
                self.start_save_dataset(gpu);
            }
            Some(SaveModalAction::Cancel) => {
                let after = self.save_dataset_modal.take().and_then(|m| m.after_save);
                if let Some(op) = after {
                    self.restore_unsaved_work_modal(gpu, op);
                }
                self.needs_repaint = true;
            }
            None => {}
        }
        true
    }

    pub(crate) fn start_save_dataset(&mut self, gpu: &GpuContext) {
        let Some((tab_id, dataset_name, dest, overwrite)) = (|| {
            let m = self.save_dataset_modal.as_ref()?;
            let dest = m.resolved_destination()?;
            let overwrite = m.is_overwrite_confirmed(&dest);
            Some((m.tab_id, m.dataset_name.clone(), dest, overwrite))
        })() else {
            if let Some(m) = self.save_dataset_modal.as_mut() {
                m.error = Some("Destination directory and valid package name are required".into());
            }
            return;
        };

        if self.is_path_open_in_tabs(&dest) {
            if let Some(m) = self.save_dataset_modal.as_mut() {
                m.error = Some("Cannot overwrite a dataset currently open in another tab".into());
            }
            return;
        }
        if std::fs::symlink_metadata(&dest).is_ok() && !overwrite {
            if let Some(m) = self.save_dataset_modal.as_mut() {
                m.error = Some("Confirm overwrite before replacing existing package".into());
            }
            return;
        }

        if self.vr.is_active() {
            self.exit_vr();
        }
        let Some(tab_idx) = self.find_tab_index_by_id(tab_id) else {
            self.save_dataset_modal = None;
            return;
        };

        if tab_idx == self.active_tab {
            let Some(session) = self.session.take() else {
                self.save_dataset_modal = None;
                return;
            };
            let dest_for_reloc = dest.clone();
            match session.relocate_package_path(|src| {
                match try_rename_package_dir(src, &dest_for_reloc, overwrite) {
                    Ok(RenameOutcome::Renamed) => Ok(Some(dest_for_reloc.clone())),
                    Ok(RenameOutcome::CrossDevice) => Ok(None),
                    Err(e) => Err(e.to_string()),
                }
            }) {
                Ok((sess, true)) => {
                    self.session = Some(sess);
                    let after_save = self.save_dataset_modal.take().and_then(|m| m.after_save);
                    self.finalize_tab_promotion(tab_id, dest);
                    if let Some(op) = after_save {
                        self.resume_after_save(gpu, op);
                    }
                }
                Ok((sess, false)) => {
                    let src = sess.path().to_path_buf();
                    self.session = Some(sess);
                    let after_save = self.save_dataset_modal.take().and_then(|m| m.after_save);
                    self.spawn_dataset_copy_worker(
                        tab_id,
                        dataset_name,
                        src,
                        dest,
                        overwrite,
                        after_save,
                    );
                }
                Err(err) => {
                    if let Some(sess) = err.session {
                        self.session = Some(*sess);
                        if let Some(m) = self.save_dataset_modal.as_mut() {
                            m.error = Some(err.message);
                        }
                    } else {
                        self.save_dataset_modal = None;
                        self.renderer = None;
                        if let Some(saved_path) = err.relocated_to {
                            self.finalize_tab_promotion(tab_id, saved_path);
                        }
                        if let Some(idx) = self.find_tab_index_by_id(tab_id) {
                            self.close_tab_unchecked(gpu, idx);
                        }
                        self.status_error = Some(err.message);
                    }
                }
            }
        } else {
            let src = match &self.tabs[tab_idx].content {
                TabContent::DormantDataset { parked, .. } => parked.path.clone(),
                _ => {
                    self.save_dataset_modal = None;
                    return;
                }
            };
            match try_rename_package_dir(&src, &dest, overwrite) {
                Ok(RenameOutcome::Renamed) => {
                    let after_save = self.save_dataset_modal.take().and_then(|m| m.after_save);
                    self.finalize_tab_promotion(tab_id, dest);
                    if let Some(op) = after_save {
                        self.resume_after_save(gpu, op);
                    }
                }
                Ok(RenameOutcome::CrossDevice) => {
                    let after_save = self.save_dataset_modal.take().and_then(|m| m.after_save);
                    self.spawn_dataset_copy_worker(
                        tab_id,
                        dataset_name,
                        src,
                        dest,
                        overwrite,
                        after_save,
                    );
                }
                Err(err) => {
                    if let Some(m) = self.save_dataset_modal.as_mut() {
                        m.error = Some(err.to_string());
                    }
                }
            }
        }
        self.needs_repaint = true;
    }

    fn spawn_dataset_copy_worker(
        &mut self,
        tab_id: u64,
        dataset_name: String,
        src: PathBuf,
        dest: PathBuf,
        overwrite: bool,
        after_save: Option<PendingTabOp>,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let (ptx, prx) = unbounded();
        let (dtx, drx) = unbounded();
        let wakeup = self.bg_wakeup.clone();
        let dest_bg = dest.clone();
        let worker = std::thread::spawn(move || {
            let res = copy_package_dir_atomic(&src, &dest_bg, overwrite, &cancel_bg, |p| {
                let _ = ptx.send(p);
            })
            .map_err(|e| e.to_string());
            let _ = dtx.send(res);
            if let Some(cb) = wakeup {
                cb();
            }
        });
        self.running_dataset_save = Some(RunningDatasetSave {
            tab_id,
            dataset_name,
            dest_path: dest,
            after_save,
            cancel,
            progress_rx: prx,
            done_rx: drx,
            last_progress: None,
            worker: Some(worker),
        });
    }

    pub(crate) fn poll_running_dataset_save(&mut self, gpu: &GpuContext) -> bool {
        let Some(run) = self.running_dataset_save.as_mut() else {
            return false;
        };
        while let Ok(p) = run.progress_rx.try_recv() {
            run.last_progress = Some(p);
        }
        let outcome = match run.done_rx.try_recv() {
            Ok(res) => Some(res),
            Err(TryRecvError::Disconnected) => {
                Some(Err("Dataset save worker terminated unexpectedly".into()))
            }
            Err(TryRecvError::Empty) => None,
        };
        let Some(res) = outcome else {
            return false;
        };
        let mut finished = self.running_dataset_save.take().unwrap();
        if let Some(handle) = finished.worker.take() {
            let _ = handle.join();
        }
        self.needs_repaint = true;

        match res {
            Ok(CopyOutcome::Copied) => {
                if let Some(idx) = self.find_tab_index_by_id(finished.tab_id) {
                    if idx == self.active_tab {
                        let rebind_res = self
                            .session
                            .as_mut()
                            .ok_or_else(|| "Active session missing".to_string())
                            .and_then(|s| s.rebind_package_path(finished.dest_path.clone()));
                        if let Err(err) = rebind_res {
                            self.status_error = Some(err);
                            return true;
                        }
                    }
                    let dest_path = std::mem::take(&mut finished.dest_path);
                    self.finalize_tab_promotion(finished.tab_id, dest_path);
                    if let Some(op) = finished.after_save.take() {
                        self.resume_after_save(gpu, op);
                    }
                }
            }
            Ok(CopyOutcome::Cancelled) => {
                if let Some(op) = finished.after_save.take() {
                    self.restore_unsaved_work_modal(gpu, op);
                }
            }
            Err(err) => {
                self.status_error = Some(err);
                if let Some(op) = finished.after_save.take() {
                    self.restore_unsaved_work_modal(gpu, op);
                }
            }
        }
        true
    }

    pub(crate) fn cancel_running_dataset_save_and_wait(&mut self) {
        if let Some(mut run) = self.running_dataset_save.take() {
            run.cancel_and_wait();
        }
    }

    pub(crate) fn finalize_tab_promotion(&mut self, tab_id: u64, dest: PathBuf) {
        let Some(idx) = self.find_tab_index_by_id(tab_id) else {
            return;
        };
        let canonical = canonical_or_raw(&dest);
        match &mut self.tabs[idx].content {
            TabContent::ActiveDataset {
                canonical_path,
                temp_guard,
                suggested_save_dir,
                ..
            } => {
                *canonical_path = canonical;
                *temp_guard = None;
                *suggested_save_dir = None;
            }
            TabContent::DormantDataset {
                canonical_path,
                parked,
                temp_guard,
                suggested_save_dir,
                ..
            } => {
                *canonical_path = canonical;
                parked.path = dest.clone();
                *temp_guard = None;
                *suggested_save_dir = None;
            }
            TabContent::Start { .. } => return,
        }
        self.config.record_recent(&dest);
        self.needs_repaint = true;
    }

    pub(crate) fn resume_after_save(&mut self, gpu: &GpuContext, op: PendingTabOp) {
        match op {
            PendingTabOp::CloseTab(id) => {
                if let Some(idx) = self.find_tab_index_by_id(id) {
                    self.request_close_tab(gpu, idx);
                }
            }
            PendingTabOp::QuitApp => {
                self.request_quit();
            }
            _ => {}
        }
    }

    pub(crate) fn restore_unsaved_work_modal(&mut self, gpu: &GpuContext, op: PendingTabOp) {
        self.tab_confirm = Some(TabConfirmModal {
            op,
            reason: TabConfirmReason::UnsavedWork,
        });
        self.prune_stale_tab_confirm(gpu);
    }
}

fn format_bytes(bytes: u64) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bytes as f64 >= GIB {
        format!("{:.2} GiB", bytes as f64 / GIB)
    } else if bytes as f64 >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB)
    } else {
        format!("{:.0} KiB", (bytes as f64 / 1024.0).max(1.0))
    }
}
