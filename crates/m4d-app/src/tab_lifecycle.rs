use crate::app::{AppUi, SidebarTab};
use crate::dialogs::DialogChannel;
use crate::modals::ModalState;
use crate::tabs::{DuplicateNotice, TabContent, TabEntry, canonical_or_raw};
use m4d_format::{PackageReader, TempPackageGuard};
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_viewer::{ViewerCommand, ViewerSession};
use std::path::{Path, PathBuf};

impl AppUi {
    pub fn open_package(&mut self, gpu: &GpuContext, path: &Path) -> Result<(), String> {
        if self.check_and_flag_duplicate(path) {
            return Err("This dataset is already open".to_string());
        }
        let open_in_new = matches!(
            self.tabs.get(self.active_tab).map(|t| &t.content),
            Some(TabContent::ActiveDataset { .. })
        );
        self.open_package_unchecked(gpu, path, open_in_new)
    }

    pub(crate) fn open_package_unchecked(
        &mut self,
        gpu: &GpuContext,
        path: &Path,
        force_new_tab: bool,
    ) -> Result<(), String> {
        self.open_package_with_origin(gpu, path, force_new_tab, None, None)
    }

    pub(crate) fn open_package_with_origin(
        &mut self,
        gpu: &GpuContext,
        path: &Path,
        force_new_tab: bool,
        temp_guard: Option<TempPackageGuard>,
        suggested_save_dir: Option<PathBuf>,
    ) -> Result<(), String> {
        let probe_reader = PackageReader::open(path).map_err(|e| e.to_string())?;
        let canonical = canonical_or_raw(path);
        let dataset_name = probe_reader.manifest().dataset_name.clone();
        let package_id = probe_reader.manifest().package_identifier;
        drop(probe_reader);

        if let Some(existing_idx) = self.find_open_dataset_tab(&canonical, Some(package_id)) {
            self.duplicate_notice = Some(DuplicateNotice {
                dataset_name,
                existing_tab_id: self.tabs[existing_idx].id,
            });
            return Err("This dataset is already open".to_string());
        }

        let parked_prev = force_new_tab
            && matches!(
                self.tabs.get(self.active_tab).map(|t| &t.content),
                Some(TabContent::ActiveDataset { .. })
            );
        if force_new_tab {
            self.park_active_tab(gpu);
        } else {
            self.unload_active_runtime(gpu);
        }

        let mut session = match ViewerSession::open(path, self.config.budgets) {
            Ok(s) => s,
            Err(e) => {
                let err = e.to_string();
                if parked_prev && !self.activate_current_tab(gpu) {
                    let combined = match self.status_error.take() {
                        Some(rb) => format!("{err}; failed to restore previous tab: {rb}"),
                        None => err,
                    };
                    self.fallback_to_start_tab(Some(combined.clone()));
                    return Err(combined);
                }
                return Err(err);
            }
        };
        session.dispatch(ViewerCommand::SetFiltering(self.config.default_filtering));
        session.dispatch(ViewerCommand::SetBackground(self.config.default_background));
        session.dispatch(ViewerCommand::SetShowHoverAid(self.config.show_hover_aid));
        session.dispatch(ViewerCommand::SetInteractiveResScale(
            self.config.interactive_motion_scale,
        ));
        session.annotations_mut().measure_config = self.config.measure_config.clone();
        self.vol3d_showing_interactive = false;
        let renderer = match VolumeRenderer::new(
            gpu,
            session.manifest().intensity_type,
            self.config.budgets.vram_bytes,
        ) {
            Ok(r) => r,
            Err(e) => {
                let err = e.to_string();
                session.close_clean();
                drop(session);
                if parked_prev && !self.activate_current_tab(gpu) {
                    let combined = match self.status_error.take() {
                        Some(rb) => format!("{err}; failed to restore previous tab: {rb}"),
                        None => err,
                    };
                    self.fallback_to_start_tab(Some(combined.clone()));
                    return Err(combined);
                }
                return Err(err);
            }
        };

        let is_temp = temp_guard.is_some();
        let active_content = TabContent::ActiveDataset {
            canonical_path: canonical,
            dataset_name,
            package_id,
            temp_guard,
            suggested_save_dir,
        };
        if force_new_tab {
            let id = self.next_tab_id();
            self.tabs.push(TabEntry {
                id,
                content: active_content,
            });
            self.active_tab = self.tabs.len() - 1;
        } else if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.content = active_content;
        } else {
            let id = self.next_tab_id();
            self.tabs.push(TabEntry {
                id,
                content: active_content,
            });
            self.active_tab = 0;
        }

        let init_error = session.annotations_mut().take_init_error();
        session.set_wakeup(self.bg_wakeup.clone());
        self.session = Some(session);
        self.renderer = Some(renderer);
        self.dialog_ch = DialogChannel::default();
        self.status_error = init_error.map(|e| format!("Annotation session error: {e}"));
        self.duplicate_notice = None;
        self.tab_confirm = None;
        self.sidebar_tab = SidebarTab::Dynamic;
        self.modals = ModalState::default();
        self.roi_interact.clear_all();
        self.roi_plot.reset();
        if !is_temp {
            self.config.record_recent(path);
        }
        self.needs_repaint = true;
        Ok(())
    }

    pub fn close_package(&mut self) {
        self.exit_vr();
        if let Some(tab_id) = self.tabs.get(self.active_tab).map(|t| t.id) {
            if self
                .running_dataset_save
                .as_ref()
                .is_some_and(|r| r.tab_id == tab_id)
            {
                self.cancel_running_dataset_save_and_wait();
            }
            if self
                .save_dataset_modal
                .as_ref()
                .is_some_and(|m| m.tab_id == tab_id)
            {
                self.save_dataset_modal = None;
            }
        }
        if let Some(mut session) = self.session.take() {
            session.close_clean();
            drop(session);
        }
        self.renderer = None;
        self.dialog_ch = DialogChannel::default();
        self.status_error = None;
        self.duplicate_notice = None;
        self.tab_confirm = None;
        self.modals = ModalState::default();
        self.roi_interact.clear_all();
        self.roi_plot.reset();
        self.vol3d_showing_interactive = false;
        self.needs_repaint = true;
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.content = TabContent::Start {
                open_dataset: None,
                import_wizard: Box::default(),
            };
        }
    }

    pub fn close_all_tabs(&mut self) {
        self.exit_vr();
        self.cancel_all_background_jobs();
        self.save_dataset_modal = None;
        if let Some(mut session) = self.session.take() {
            session.close_clean();
            drop(session);
        }
        self.renderer = None;
        for tab in &mut self.tabs {
            if let TabContent::DormantDataset { parked, .. } = &mut tab.content {
                parked.close_clean();
            }
        }
        let id = self.next_tab_id();
        self.tabs = vec![TabEntry::new_start(id)];
        self.active_tab = 0;
        self.dialog_ch = DialogChannel::default();
        self.status_error = None;
        self.duplicate_notice = None;
        self.tab_confirm = None;
        self.modals = ModalState::default();
        self.roi_interact.clear_all();
        self.roi_plot.reset();
        self.vol3d_showing_interactive = false;
        self.needs_repaint = true;
    }

    pub(crate) fn cancel_active_background_jobs(&mut self) {
        self.cancel_running_dataset_save_and_wait();
        if let Some(TabContent::Start { import_wizard, .. }) =
            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
        {
            import_wizard.cancel_and_wait();
            import_wizard.decline_pending_warnings();
        }
        if let Some(session) = self.session.as_mut() {
            session.annotations_mut().cancel_pending_seg_job_and_wait();
            session.annotations_mut().stop_all_roi_workers_and_join();
        }
    }

    pub(crate) fn cancel_all_background_jobs(&mut self) {
        self.cancel_running_dataset_save_and_wait();
        for tab in &mut self.tabs {
            if let TabContent::Start { import_wizard, .. } = &mut tab.content {
                import_wizard.cancel_and_wait();
                import_wizard.decline_pending_warnings();
            }
        }
        if let Some(session) = self.session.as_mut() {
            session.annotations_mut().cancel_pending_seg_job_and_wait();
            session.annotations_mut().stop_all_roi_workers_and_join();
        }
    }

    fn fallback_to_start_tab(&mut self, err: Option<String>) {
        let id = self.next_tab_id();
        self.tabs.push(TabEntry::new_start(id));
        self.active_tab = self.tabs.len() - 1;
        self.status_error = err;
        self.needs_repaint = true;
    }

    fn unload_active_runtime(&mut self, gpu: &GpuContext) {
        if let Some(TabContent::Start { import_wizard, .. }) =
            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
        {
            import_wizard.cancel_glass_detect();
        }
        self.exit_vr();
        self.roi_interact.clear_all();
        self.roi_plot.reset();
        let had_gpu = self.renderer.is_some();
        if let Some(mut session) = self.session.take() {
            session.annotations_mut().stop_all_roi_workers_and_join();
            session.close_clean();
        }
        self.renderer = None;
        if had_gpu {
            gpu.wait_idle();
        }
    }

    pub(crate) fn park_active_tab(&mut self, gpu: &GpuContext) {
        if let Some(TabContent::Start { import_wizard, .. }) =
            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
        {
            import_wizard.cancel_glass_detect();
        }
        self.exit_vr();
        self.roi_interact.clear_all();
        self.roi_plot.reset();
        let had_gpu = self.renderer.is_some();
        let parked_session = self.session.take().map(|mut s| {
            s.annotations_mut().stop_all_roi_workers_and_join();
            s.park()
        });
        self.renderer = None;
        if had_gpu {
            gpu.wait_idle();
        }
        self.dialog_ch = DialogChannel::default();
        self.modals = ModalState::default();
        self.roi_interact.clear_all();
        self.roi_plot.reset();
        self.vol3d_showing_interactive = false;
        if let Some(parked) = parked_session
            && let Some(tab) = self.tabs.get_mut(self.active_tab)
        {
            let (canonical_path, temp_guard, suggested_save_dir) = match &mut tab.content {
                TabContent::ActiveDataset {
                    canonical_path,
                    temp_guard,
                    suggested_save_dir,
                    ..
                } => (
                    canonical_path.clone(),
                    temp_guard.take(),
                    suggested_save_dir.take(),
                ),
                _ => (canonical_or_raw(&parked.path), None, None),
            };
            tab.content = TabContent::DormantDataset {
                canonical_path,
                parked: Box::new(parked),
                sidebar_tab: self.sidebar_tab,
                temp_guard,
                suggested_save_dir,
            };
        }
    }

    pub(crate) fn switch_tab_unchecked(&mut self, gpu: &GpuContext, target_idx: usize) {
        if target_idx == self.active_tab || target_idx >= self.tabs.len() {
            return;
        }
        let prev_idx = self.active_tab;
        self.park_active_tab(gpu);
        self.active_tab = target_idx;
        self.duplicate_notice = None;
        self.status_error = None;
        if !self.activate_current_tab(gpu) {
            let err = self.status_error.clone();
            self.active_tab = prev_idx;
            if !self.activate_current_tab(gpu) {
                let fallback_err = match (err, self.status_error.clone()) {
                    (Some(a), Some(b)) if a != b => Some(format!("{a} (rollback failed: {b})")),
                    (Some(a), _) => Some(a),
                    (None, b) => b,
                };
                self.fallback_to_start_tab(fallback_err);
            } else {
                self.status_error = err;
            }
        }
    }

    pub(crate) fn new_start_tab_unchecked(&mut self, gpu: &GpuContext) {
        self.park_active_tab(gpu);
        let id = self.next_tab_id();
        self.tabs.push(TabEntry::new_start(id));
        self.active_tab = self.tabs.len() - 1;
        self.duplicate_notice = None;
        self.status_error = None;
        self.needs_repaint = true;
    }

    pub(crate) fn close_tab_unchecked(&mut self, gpu: &GpuContext, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        let closing_tab_id = self.tabs[idx].id;
        if self
            .running_dataset_save
            .as_ref()
            .is_some_and(|r| r.tab_id == closing_tab_id)
        {
            self.cancel_running_dataset_save_and_wait();
        }
        if self
            .save_dataset_modal
            .as_ref()
            .is_some_and(|m| m.tab_id == closing_tab_id)
        {
            self.save_dataset_modal = None;
        }
        self.duplicate_notice = None;
        let closing_active = idx == self.active_tab;
        if closing_active {
            self.unload_active_runtime(gpu);
            self.dialog_ch = DialogChannel::default();
            self.modals = ModalState::default();
        }
        let mut removed = self.tabs.remove(idx);
        match &mut removed.content {
            TabContent::DormantDataset { parked, .. } => {
                parked.close_clean();
            }
            TabContent::Start { import_wizard, .. } => {
                import_wizard.cancel_and_wait();
                import_wizard.decline_pending_warnings();
            }
            TabContent::ActiveDataset { .. } => {}
        }
        drop(removed);

        if self.tabs.is_empty() {
            let id = self.next_tab_id();
            self.tabs.push(TabEntry::new_start(id));
            self.active_tab = 0;
            self.status_error = None;
            self.needs_repaint = true;
            return;
        }

        if closing_active {
            self.active_tab = idx.min(self.tabs.len() - 1);
            self.status_error = None;
            if !self.activate_current_tab(gpu) {
                let err = self.status_error.clone();
                self.fallback_to_start_tab(err);
            }
        } else if idx < self.active_tab {
            self.active_tab -= 1;
        }
        self.needs_repaint = true;
    }

    fn activate_current_tab(&mut self, gpu: &GpuContext) -> bool {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return false;
        };
        if !matches!(tab.content, TabContent::DormantDataset { .. }) {
            self.needs_repaint = true;
            return true;
        }
        let prev = std::mem::replace(
            &mut tab.content,
            TabContent::Start {
                open_dataset: None,
                import_wizard: Box::default(),
            },
        );
        let TabContent::DormantDataset {
            canonical_path,
            parked,
            sidebar_tab,
            temp_guard,
            suggested_save_dir,
        } = prev
        else {
            return false;
        };
        let dataset_name = parked.dataset_name.clone();
        let package_id = parked.package_id;
        let ok = match ViewerSession::resume(*parked, self.config.budgets) {
            Ok(mut session) => match VolumeRenderer::new(
                gpu,
                session.manifest().intensity_type,
                self.config.budgets.vram_bytes,
            ) {
                Ok(renderer) => {
                    let init_error = session.annotations_mut().take_init_error();
                    session.set_wakeup(self.bg_wakeup.clone());
                    self.session = Some(session);
                    self.renderer = Some(renderer);
                    self.sidebar_tab = sidebar_tab;
                    self.vol3d_showing_interactive = false;
                    self.status_error =
                        init_error.map(|e| format!("Annotation session error: {e}"));
                    self.tabs[self.active_tab].content = TabContent::ActiveDataset {
                        canonical_path,
                        dataset_name,
                        package_id,
                        temp_guard,
                        suggested_save_dir,
                    };
                    true
                }
                Err(err) => {
                    self.tabs[self.active_tab].content = TabContent::DormantDataset {
                        canonical_path,
                        parked: Box::new(session.park()),
                        sidebar_tab,
                        temp_guard,
                        suggested_save_dir,
                    };
                    self.status_error = Some(err.to_string());
                    false
                }
            },
            Err((parked, err)) => {
                self.tabs[self.active_tab].content = TabContent::DormantDataset {
                    canonical_path,
                    parked,
                    sidebar_tab,
                    temp_guard,
                    suggested_save_dir,
                };
                self.status_error = Some(err);
                false
            }
        };
        self.needs_repaint = true;
        ok
    }
}
