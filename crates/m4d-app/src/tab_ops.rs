use crate::app::AppUi;
use crate::close_modal::{UnsavedModalAction, UnsavedTabSummary};
use crate::tabs::{
    DuplicateNotice, PendingTabOp, TabBarAction, TabConfirmModal, TabConfirmReason, TabContent,
    TabEntry, canonical_or_raw, show_tab_bar,
};
use crate::theme::UiPalette;
use m4d_format::PackageReader;
use m4d_render::GpuContext;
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

    pub fn active_tab_has_pending_warnings(&self) -> bool {
        self.tabs
            .get(self.active_tab)
            .is_some_and(TabEntry::has_pending_warnings)
    }

    pub fn active_tab_is_temporary(&self) -> bool {
        self.tabs
            .get(self.active_tab)
            .is_some_and(TabEntry::is_temporary)
    }

    pub fn has_dataset_save_modal(&self) -> bool {
        self.save_dataset_modal.is_some() || self.running_dataset_save.is_some()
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

    pub(crate) fn unsaved_summaries_for_op(&self, op: &PendingTabOp) -> Vec<UnsavedTabSummary> {
        let mut out = Vec::new();
        match op {
            PendingTabOp::CloseTab(id) => {
                if let Some(idx) = self.find_tab_index_by_id(*id) {
                    let is_active = idx == self.active_tab;
                    let flags = self.tabs[idx].unsaved_flags(if is_active {
                        self.session.as_ref()
                    } else {
                        None
                    });
                    if flags.any() {
                        out.push(UnsavedTabSummary {
                            tab_id: *id,
                            title: self.tabs[idx].title(),
                            is_active,
                            flags,
                        });
                    }
                }
            }
            PendingTabOp::QuitApp => {
                for (i, tab) in self.tabs.iter().enumerate() {
                    let is_active = i == self.active_tab;
                    let flags = tab.unsaved_flags(if is_active {
                        self.session.as_ref()
                    } else {
                        None
                    });
                    if flags.any() {
                        out.push(UnsavedTabSummary {
                            tab_id: tab.id,
                            title: tab.title(),
                            is_active,
                            flags,
                        });
                    }
                }
            }
            _ => {}
        }
        out
    }

    pub(crate) fn prune_stale_tab_confirm(&mut self, gpu: &GpuContext) {
        let Some(conf) = self.tab_confirm.clone() else {
            return;
        };
        if conf.reason == TabConfirmReason::UnsavedWork {
            if !self.unsaved_summaries_for_op(&conf.op).is_empty() {
                return;
            }
            self.tab_confirm = None;
            self.needs_repaint = true;
            match conf.op {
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
            return;
        }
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
            TabConfirmReason::CancelFill => matches!(
                self.session
                    .as_ref()
                    .and_then(|s| s.annotations().pending_seg_job_status()),
                Some(m4d_viewer::SegJobStatus::Fill { .. })
            ),
            TabConfirmReason::CancelMorph => matches!(
                self.session
                    .as_ref()
                    .and_then(|s| s.annotations().pending_seg_job_status()),
                Some(m4d_viewer::SegJobStatus::Morph { .. })
            ),
            TabConfirmReason::ClearUndoRedo => true,
            TabConfirmReason::UnsavedWork => false,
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
            if let Some(status) = session.annotations().pending_seg_job_status() {
                return Some(match status {
                    m4d_viewer::SegJobStatus::Fill { .. } => TabConfirmReason::CancelFill,
                    m4d_viewer::SegJobStatus::Morph { .. } => TabConfirmReason::CancelMorph,
                });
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
            && let Some(status) = self
                .session
                .as_ref()
                .and_then(|s| s.annotations().pending_seg_job_status())
        {
            return Some(match status {
                m4d_viewer::SegJobStatus::Fill { .. } => TabConfirmReason::CancelFill,
                m4d_viewer::SegJobStatus::Morph { .. } => TabConfirmReason::CancelMorph,
            });
        }
        let flags = tab.unsaved_flags(if idx == self.active_tab {
            self.session.as_ref()
        } else {
            None
        });
        if flags.any() {
            return Some(TabConfirmReason::UnsavedWork);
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
        if let Some(status) = self
            .session
            .as_ref()
            .and_then(|s| s.annotations().pending_seg_job_status())
        {
            return Some(match status {
                m4d_viewer::SegJobStatus::Fill { .. } => TabConfirmReason::CancelFill,
                m4d_viewer::SegJobStatus::Morph { .. } => TabConfirmReason::CancelMorph,
            });
        }
        for (i, tab) in self.tabs.iter().enumerate() {
            let active_s = (i == self.active_tab)
                .then_some(self.session.as_ref())
                .flatten();
            if tab.unsaved_flags(active_s).any() {
                return Some(TabConfirmReason::UnsavedWork);
            }
        }
        None
    }

    fn open_tab_confirm(&mut self, op: PendingTabOp, reason: TabConfirmReason) {
        self.save_dataset_modal = None;
        self.tab_confirm = Some(TabConfirmModal { op, reason });
        self.needs_repaint = true;
    }

    pub fn request_switch_tab(&mut self, gpu: &GpuContext, target_idx: usize) {
        if target_idx >= self.tabs.len()
            || target_idx == self.active_tab
            || self.vr.is_active()
            || self.has_dataset_save_modal()
        {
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
        if self.vr.is_active() || self.has_dataset_save_modal() {
            return;
        }
        if let Some(reason) = self.active_tab_switch_guard() {
            self.open_tab_confirm(PendingTabOp::NewTab, reason);
            return;
        }
        self.new_start_tab_unchecked(gpu);
    }

    pub fn request_open_in_new_tab(&mut self, gpu: &GpuContext, path: &Path) {
        if self.vr.is_active() || self.has_dataset_save_modal() {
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
        if idx >= self.tabs.len() || self.vr.is_active() || self.has_dataset_save_modal() {
            return;
        }
        let tab_id = self.tabs[idx].id;
        if let Some(reason) = self.tab_close_guard(idx) {
            self.open_tab_confirm(PendingTabOp::CloseTab(tab_id), reason);
            return;
        }
        self.close_tab_unchecked(gpu, idx);
    }

    pub fn reorder_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len()
            || to >= self.tabs.len()
            || from == to
            || self.vr.is_active()
            || self.has_blocking_overlay()
        {
            return;
        }
        let active_id = self.tabs[self.active_tab].id;
        let entry = self.tabs.remove(from);
        self.tabs.insert(to, entry);
        self.active_tab = self
            .tabs
            .iter()
            .position(|t| t.id == active_id)
            .unwrap_or(0);
        self.needs_repaint = true;
    }

    pub(crate) fn draw_dataset_tab_bar(
        &mut self,
        ui: &mut egui::Ui,
        gpu: &GpuContext,
        blocking_overlay: bool,
        pal: &UiPalette,
        modal_dismissed_esc: &mut bool,
    ) -> (bool, bool) {
        let resources = self.resource_view_data(gpu);
        let theme = self.config.theme;
        let auto_memory = self.config.auto_memory;
        let mut tab_out = None;
        let tab_frame = egui::Frame::new()
            .fill(pal.background)
            .inner_margin(egui::Margin::symmetric(8, 2));
        egui::Panel::top("dataset-tabs")
            .frame(tab_frame)
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.add_enabled_ui(!blocking_overlay, |ui| {
                    tab_out = Some(show_tab_bar(
                        ui,
                        &self.tabs,
                        self.active_tab,
                        self.session.as_ref(),
                        theme,
                        auto_memory,
                        &resources,
                        pal,
                    ));
                });
            });
        let Some(out) = tab_out else {
            return (false, false);
        };
        if out.popup_state_changed {
            self.needs_repaint = true;
        }
        if out.esc_consumed {
            *modal_dismissed_esc = true;
            self.needs_repaint = true;
        }
        if let Some((budgets, auto)) = out.updated_budgets {
            self.apply_memory_budgets(gpu, budgets, auto);
        }
        if let Some(act) = out.action {
            match act {
                TabBarAction::Select(idx) => self.request_switch_tab(gpu, idx),
                TabBarAction::Close(idx) => self.request_close_tab(gpu, idx),
                TabBarAction::NewTab => self.request_new_tab(gpu),
                TabBarAction::Reorder { from, to } => self.reorder_tab(from, to),
            }
        }
        (out.telemetry_open, out.toggle_theme)
    }

    pub fn request_quit(&mut self) {
        if self.running_dataset_save.is_some() {
            self.needs_repaint = true;
            return;
        }
        self.save_dataset_modal = None;
        if let Some(reason) = self.quit_guard() {
            self.open_tab_confirm(PendingTabOp::QuitApp, reason);
            return;
        }
        self.quit_requested = true;
    }

    pub(crate) fn handle_unsaved_modal_action(
        &mut self,
        gpu: &GpuContext,
        op: PendingTabOp,
        action: UnsavedModalAction,
    ) {
        match action {
            UnsavedModalAction::SaveTempDataset(tab_id) => {
                self.open_save_dataset_modal(tab_id, Some(op));
            }
            UnsavedModalAction::SaveActiveSeg => {
                if self.vr.is_active() {
                    self.exit_vr();
                }
                if let Some(session) = self.session.as_mut() {
                    let _ = session.annotations_mut().finish_seg_stroke(false);
                }
                self.trigger_save_seg_sqlite();
                self.prune_stale_tab_confirm(gpu);
            }
            UnsavedModalAction::SaveActiveTracks => {
                if self.vr.is_active() {
                    self.exit_vr();
                }
                self.trigger_save_tracks_sqlite();
                self.prune_stale_tab_confirm(gpu);
            }
            UnsavedModalAction::SaveActiveRois => {
                if self.vr.is_active() {
                    self.exit_vr();
                }
                self.trigger_save_rois_sqlite();
                self.prune_stale_tab_confirm(gpu);
            }
            UnsavedModalAction::SwitchToTab(tab_id) => {
                self.tab_confirm = None;
                if self.vr.is_active() {
                    self.exit_vr();
                }
                if let Some(idx) = self.find_tab_index_by_id(tab_id) {
                    self.request_switch_tab(gpu, idx);
                }
            }
            UnsavedModalAction::DiscardAndProceed => {
                self.tab_confirm = None;
                self.execute_pending_tab_op(
                    gpu,
                    TabConfirmModal {
                        op,
                        reason: TabConfirmReason::UnsavedWork,
                    },
                );
            }
            UnsavedModalAction::Cancel => {
                self.tab_confirm = None;
                self.needs_repaint = true;
            }
        }
    }

    pub(crate) fn execute_pending_tab_op(&mut self, gpu: &GpuContext, conf: TabConfirmModal) {
        let was_cancel_job = matches!(
            conf.reason,
            TabConfirmReason::CancelPreprocessing
                | TabConfirmReason::DiscardPendingPackage
                | TabConfirmReason::CancelFill
                | TabConfirmReason::CancelMorph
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
                    session.annotations_mut().cancel_pending_seg_job_and_wait();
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
