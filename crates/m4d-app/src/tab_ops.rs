use crate::app::{AppUi, SidebarTab};
use crate::dialogs::DialogChannel;
use crate::modals::ModalState;
use crate::tabs::{
    DuplicateNotice, PendingTabOp, TabConfirmModal, TabConfirmReason, TabContent, TabEntry,
    canonical_or_raw,
};
use m4d_format::PackageReader;
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_viewer::{ViewerCommand, ViewerSession};
use std::path::Path;
use uuid::Uuid;

impl AppUi {
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn active_tab_index(&self) -> usize {
        self.active_tab
    }

    pub fn has_duplicate_notice(&self) -> bool {
        self.duplicate_notice.is_some()
    }

    pub fn has_pending_tab_confirm(&self) -> bool {
        self.tab_confirm.is_some()
    }

    pub fn active_tab_is_preprocessing(&self) -> bool {
        self.tabs
            .get(self.active_tab)
            .is_some_and(TabEntry::is_preprocessing)
    }

    pub(crate) fn next_tab_id(&mut self) -> u64 {
        let id = self.next_tab_id;
        self.next_tab_id = self.next_tab_id.wrapping_add(1);
        id
    }

    pub(crate) fn find_tab_index_by_id(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    pub(crate) fn find_open_dataset_tab(
        &self,
        canonical: &Path,
        pkg_id: Option<Uuid>,
    ) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| t.matches_dataset(canonical, pkg_id))
    }

    pub(crate) fn is_path_open_in_tabs(&self, path: &Path) -> bool {
        let canonical = canonical_with_parent_fallback(path);
        self.find_open_dataset_tab(&canonical, None).is_some()
    }

    pub(crate) fn prune_stale_tab_confirm(&mut self) {
        let Some(ref conf) = self.tab_confirm else {
            return;
        };
        let still_valid = match conf.reason {
            TabConfirmReason::CancelPreprocessing => match &conf.op {
                PendingTabOp::QuitApp => self.tabs.iter().any(TabEntry::is_preprocessing),
                PendingTabOp::CloseTab(id) => self
                    .find_tab_index_by_id(*id)
                    .and_then(|i| self.tabs.get(i))
                    .is_some_and(TabEntry::is_preprocessing),
                _ => self
                    .tabs
                    .get(self.active_tab)
                    .is_some_and(TabEntry::is_preprocessing),
            },
            TabConfirmReason::DiscardPendingPackage => match &conf.op {
                PendingTabOp::QuitApp => self.tabs.iter().any(TabEntry::has_pending_warnings),
                PendingTabOp::CloseTab(id) => self
                    .find_tab_index_by_id(*id)
                    .and_then(|i| self.tabs.get(i))
                    .is_some_and(TabEntry::has_pending_warnings),
                _ => self
                    .tabs
                    .get(self.active_tab)
                    .is_some_and(TabEntry::has_pending_warnings),
            },
            TabConfirmReason::CancelFill => self
                .session
                .as_ref()
                .is_some_and(|s| s.annotations().is_fill_running()),
            TabConfirmReason::ClearUndoRedo | TabConfirmReason::DiscardUnsaved => true,
        };
        if !still_valid {
            self.tab_confirm = None;
            self.needs_repaint = true;
        }
    }

    pub(crate) fn active_tab_switch_guard(&self) -> Option<TabConfirmReason> {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            if tab.is_preprocessing() {
                return Some(TabConfirmReason::CancelPreprocessing);
            }
            if tab.has_pending_warnings() {
                return Some(TabConfirmReason::DiscardPendingPackage);
            }
        }
        if let Some(session) = self.session.as_ref() {
            if session.annotations().is_fill_running() {
                return Some(TabConfirmReason::CancelFill);
            }
            if session.has_undo_or_redo() {
                return Some(TabConfirmReason::ClearUndoRedo);
            }
        }
        None
    }

    pub(crate) fn tab_close_guard(&self, idx: usize) -> Option<TabConfirmReason> {
        let tab = self.tabs.get(idx)?;
        if tab.is_preprocessing() {
            return Some(TabConfirmReason::CancelPreprocessing);
        }
        if tab.has_pending_warnings() {
            return Some(TabConfirmReason::DiscardPendingPackage);
        }
        if idx == self.active_tab
            && self
                .session
                .as_ref()
                .is_some_and(|s| s.annotations().is_fill_running())
        {
            return Some(TabConfirmReason::CancelFill);
        }
        if tab.has_unsaved_changes(if idx == self.active_tab {
            self.session.as_ref()
        } else {
            None
        }) {
            return Some(TabConfirmReason::DiscardUnsaved);
        }
        None
    }

    pub(crate) fn quit_guard(&self) -> Option<TabConfirmReason> {
        if self.tabs.iter().any(TabEntry::is_preprocessing) {
            return Some(TabConfirmReason::CancelPreprocessing);
        }
        if self.tabs.iter().any(TabEntry::has_pending_warnings) {
            return Some(TabConfirmReason::DiscardPendingPackage);
        }
        if self
            .session
            .as_ref()
            .is_some_and(|s| s.annotations().is_fill_running())
        {
            return Some(TabConfirmReason::CancelFill);
        }
        for (i, tab) in self.tabs.iter().enumerate() {
            let active_s = (i == self.active_tab)
                .then_some(self.session.as_ref())
                .flatten();
            if tab.has_unsaved_changes(active_s) {
                return Some(TabConfirmReason::DiscardUnsaved);
            }
        }
        None
    }

    fn open_tab_confirm(&mut self, op: PendingTabOp, reason: TabConfirmReason) {
        self.tab_confirm = Some(TabConfirmModal { op, reason });
        self.needs_repaint = true;
    }

    pub fn request_switch_tab(&mut self, gpu: &GpuContext, target_idx: usize) {
        if target_idx >= self.tabs.len() || target_idx == self.active_tab || self.vr.is_active() {
            return;
        }
        let target_id = self.tabs[target_idx].id;
        if let Some(reason) = self.active_tab_switch_guard() {
            self.open_tab_confirm(PendingTabOp::SwitchTo(target_id), reason);
            return;
        }
        self.switch_tab_unchecked(gpu, target_idx);
    }

    pub fn request_new_tab(&mut self, gpu: &GpuContext) {
        if self.vr.is_active() {
            return;
        }
        if let Some(reason) = self.active_tab_switch_guard() {
            self.open_tab_confirm(PendingTabOp::NewTab, reason);
            return;
        }
        self.new_start_tab_unchecked(gpu);
    }

    pub fn request_open_in_new_tab(&mut self, gpu: &GpuContext, path: &Path) {
        if self.vr.is_active() {
            return;
        }
        if self.check_and_flag_duplicate(path) {
            return;
        }
        if let Some(reason) = self.active_tab_switch_guard() {
            self.open_tab_confirm(PendingTabOp::OpenInNewTab(path.to_path_buf()), reason);
            return;
        }
        if let Err(err) = self.open_package_unchecked(gpu, path, true) {
            self.status_error = Some(err);
        }
    }

    pub fn request_close_tab(&mut self, gpu: &GpuContext, idx: usize) {
        if idx >= self.tabs.len() || self.vr.is_active() {
            return;
        }
        let tab_id = self.tabs[idx].id;
        if let Some(reason) = self.tab_close_guard(idx) {
            self.open_tab_confirm(PendingTabOp::CloseTab(tab_id), reason);
            return;
        }
        self.close_tab_unchecked(gpu, idx);
    }

    pub fn request_quit(&mut self) {
        if let Some(reason) = self.quit_guard() {
            self.open_tab_confirm(PendingTabOp::QuitApp, reason);
            return;
        }
        self.quit_requested = true;
    }

    pub(crate) fn execute_pending_tab_op(&mut self, gpu: &GpuContext, conf: TabConfirmModal) {
        let was_cancel_job = matches!(
            conf.reason,
            TabConfirmReason::CancelPreprocessing
                | TabConfirmReason::DiscardPendingPackage
                | TabConfirmReason::CancelFill
        );
        match conf.op {
            PendingTabOp::SwitchTo(target_id) => {
                self.cancel_active_background_jobs();
                let Some(target_idx) = self.find_tab_index_by_id(target_id) else {
                    return;
                };
                if was_cancel_job && let Some(next_reason) = self.active_tab_switch_guard() {
                    self.open_tab_confirm(PendingTabOp::SwitchTo(target_id), next_reason);
                    return;
                }
                self.switch_tab_unchecked(gpu, target_idx);
            }
            PendingTabOp::NewTab => {
                self.cancel_active_background_jobs();
                if was_cancel_job && let Some(next_reason) = self.active_tab_switch_guard() {
                    self.open_tab_confirm(PendingTabOp::NewTab, next_reason);
                    return;
                }
                self.new_start_tab_unchecked(gpu);
            }
            PendingTabOp::OpenInNewTab(path) => {
                self.cancel_active_background_jobs();
                if was_cancel_job && let Some(next_reason) = self.active_tab_switch_guard() {
                    self.open_tab_confirm(PendingTabOp::OpenInNewTab(path), next_reason);
                    return;
                }
                if !self.check_and_flag_duplicate(&path)
                    && let Err(err) = self.open_package_unchecked(gpu, &path, true)
                {
                    self.status_error = Some(err);
                }
            }
            PendingTabOp::CloseTab(tab_id) => {
                let Some(idx) = self.find_tab_index_by_id(tab_id) else {
                    return;
                };
                if let Some(TabContent::Start { import_wizard, .. }) =
                    self.tabs.get_mut(idx).map(|t| &mut t.content)
                {
                    import_wizard.cancel_and_wait();
                    import_wizard.decline_pending_warnings();
                }
                if idx == self.active_tab
                    && let Some(session) = self.session.as_mut()
                {
                    session.annotations_mut().cancel_pending_fill_and_wait();
                }
                if was_cancel_job && let Some(next_reason) = self.tab_close_guard(idx) {
                    self.open_tab_confirm(PendingTabOp::CloseTab(tab_id), next_reason);
                    return;
                }
                self.close_tab_unchecked(gpu, idx);
            }
            PendingTabOp::QuitApp => {
                self.cancel_all_background_jobs();
                if was_cancel_job && let Some(next_reason) = self.quit_guard() {
                    self.open_tab_confirm(PendingTabOp::QuitApp, next_reason);
                    return;
                }
                self.quit_requested = true;
            }
        }
    }

    pub(crate) fn check_and_flag_duplicate(&mut self, path: &Path) -> bool {
        let canonical = canonical_or_raw(path);
        let probed = PackageReader::open(path).ok();
        let pkg_id = probed.as_ref().map(|r| r.manifest().package_identifier);
        if let Some(existing_idx) = self.find_open_dataset_tab(&canonical, pkg_id) {
            let name = probed
                .as_ref()
                .map(|r| r.manifest().dataset_name.clone())
                .unwrap_or_else(|| self.tabs[existing_idx].title());
            self.duplicate_notice = Some(DuplicateNotice {
                dataset_name: name,
                existing_tab_id: self.tabs[existing_idx].id,
            });
            self.needs_repaint = true;
            return true;
        }
        false
    }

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
        session.dispatch(ViewerCommand::SetShowCrosshairs(
            self.config.show_crosshairs,
        ));
        session.dispatch(ViewerCommand::SetInteractiveResScale(
            self.config.interactive_motion_scale,
        ));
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

        let active_content = TabContent::ActiveDataset {
            canonical_path: canonical,
            dataset_name,
            package_id,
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
        self.session = Some(session);
        self.renderer = Some(renderer);
        self.dialog_ch = DialogChannel::default();
        self.status_error = init_error.map(|e| format!("Annotation session error: {e}"));
        self.duplicate_notice = None;
        self.sidebar_tab = SidebarTab::Dynamic;
        self.modals = ModalState::default();
        self.config.record_recent(path);
        self.needs_repaint = true;
        Ok(())
    }

    pub fn close_package(&mut self) {
        self.exit_vr();
        if let Some(mut session) = self.session.take() {
            session.close_clean();
        }
        self.renderer = None;
        self.dialog_ch = DialogChannel::default();
        self.status_error = None;
        self.duplicate_notice = None;
        self.tab_confirm = None;
        self.modals = ModalState::default();
        self.vol3d_showing_interactive = false;
        self.needs_repaint = true;
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.content = TabContent::Start {
                open_dataset: None,
                import_wizard: Box::default(),
                settings_open: false,
            };
        }
    }

    pub fn close_all_tabs(&mut self) {
        self.exit_vr();
        self.cancel_all_background_jobs();
        if let Some(mut session) = self.session.take() {
            session.close_clean();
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
        self.vol3d_showing_interactive = false;
        self.needs_repaint = true;
    }

    fn cancel_active_background_jobs(&mut self) {
        if let Some(TabContent::Start { import_wizard, .. }) =
            self.tabs.get_mut(self.active_tab).map(|t| &mut t.content)
        {
            import_wizard.cancel_and_wait();
            import_wizard.decline_pending_warnings();
        }
        if let Some(session) = self.session.as_mut() {
            session.annotations_mut().cancel_pending_fill_and_wait();
        }
    }

    fn cancel_all_background_jobs(&mut self) {
        for tab in &mut self.tabs {
            if let TabContent::Start { import_wizard, .. } = &mut tab.content {
                import_wizard.cancel_and_wait();
                import_wizard.decline_pending_warnings();
            }
        }
        if let Some(session) = self.session.as_mut() {
            session.annotations_mut().cancel_pending_fill_and_wait();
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
        self.exit_vr();
        let had_gpu = self.renderer.is_some();
        if let Some(mut session) = self.session.take() {
            session.close_clean();
        }
        self.renderer = None;
        if had_gpu {
            gpu.wait_idle();
        }
    }

    pub(crate) fn park_active_tab(&mut self, gpu: &GpuContext) {
        self.exit_vr();
        let had_gpu = self.renderer.is_some();
        let parked_session = self.session.take().map(ViewerSession::park);
        self.renderer = None;
        if had_gpu {
            gpu.wait_idle();
        }
        self.dialog_ch = DialogChannel::default();
        self.modals = ModalState::default();
        self.vol3d_showing_interactive = false;
        if let Some(parked) = parked_session
            && let Some(tab) = self.tabs.get_mut(self.active_tab)
        {
            let canonical_path = match &tab.content {
                TabContent::ActiveDataset { canonical_path, .. } => canonical_path.clone(),
                _ => canonical_or_raw(&parked.path),
            };
            tab.content = TabContent::DormantDataset {
                canonical_path,
                parked: Box::new(parked),
                sidebar_tab: self.sidebar_tab,
            };
        }
    }

    fn switch_tab_unchecked(&mut self, gpu: &GpuContext, target_idx: usize) {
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

    fn new_start_tab_unchecked(&mut self, gpu: &GpuContext) {
        self.park_active_tab(gpu);
        let id = self.next_tab_id();
        self.tabs.push(TabEntry::new_start(id));
        self.active_tab = self.tabs.len() - 1;
        self.duplicate_notice = None;
        self.status_error = None;
        self.needs_repaint = true;
    }

    fn close_tab_unchecked(&mut self, gpu: &GpuContext, idx: usize) {
        if idx >= self.tabs.len() {
            return;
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
                settings_open: false,
            },
        );
        let TabContent::DormantDataset {
            canonical_path,
            parked,
            sidebar_tab,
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
                    };
                    true
                }
                Err(err) => {
                    self.tabs[self.active_tab].content = TabContent::DormantDataset {
                        canonical_path,
                        parked: Box::new(session.park()),
                        sidebar_tab,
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
                };
                self.status_error = Some(err);
                false
            }
        };
        self.needs_repaint = true;
        ok
    }
}

fn canonical_with_parent_fallback(path: &Path) -> std::path::PathBuf {
    if let Ok(c) = std::fs::canonicalize(path) {
        return c;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name())
        && let Ok(cp) = std::fs::canonicalize(parent)
    {
        return cp.join(name);
    }
    path.to_path_buf()
}
