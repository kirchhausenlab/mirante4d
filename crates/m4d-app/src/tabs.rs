use crate::app::SidebarTab;
use crate::icons::{Icon, icon_button};
use crate::import_state::ImportWizardState;
use crate::start_ui::OpenDatasetState;
use crate::theme::{UiPalette, semibold_text};
use egui::{CornerRadius, RichText, Sense, Stroke, Vec2};
use m4d_viewer::{ParkedSession, ViewerSession};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) enum TabContent {
    Start {
        open_dataset: Option<OpenDatasetState>,
        import_wizard: Box<ImportWizardState>,
        settings_open: bool,
    },
    ActiveDataset {
        canonical_path: PathBuf,
        dataset_name: String,
        package_id: Uuid,
    },
    DormantDataset {
        canonical_path: PathBuf,
        parked: Box<ParkedSession>,
        sidebar_tab: SidebarTab,
    },
}

pub(crate) struct TabEntry {
    pub id: u64,
    pub content: TabContent,
}

impl TabEntry {
    pub(crate) fn new_start(id: u64) -> Self {
        Self {
            id,
            content: TabContent::Start {
                open_dataset: None,
                import_wizard: Box::new(ImportWizardState::default()),
                settings_open: false,
            },
        }
    }

    pub(crate) fn title(&self) -> String {
        match &self.content {
            TabContent::Start { import_wizard, .. } => {
                if import_wizard.open {
                    "Set up dataset".to_string()
                } else {
                    "New Tab".to_string()
                }
            }
            TabContent::ActiveDataset { dataset_name, .. } => dataset_name.clone(),
            TabContent::DormantDataset { parked, .. } => parked.dataset_name.clone(),
        }
    }

    pub(crate) fn is_preprocessing(&self) -> bool {
        match &self.content {
            TabContent::Start { import_wizard, .. } => import_wizard.running.is_some(),
            _ => false,
        }
    }

    pub(crate) fn has_pending_warnings(&self) -> bool {
        match &self.content {
            TabContent::Start { import_wizard, .. } => import_wizard.pending_warnings.is_some(),
            _ => false,
        }
    }

    pub(crate) fn has_unsaved_changes(&self, active_session: Option<&ViewerSession>) -> bool {
        match &self.content {
            TabContent::Start { .. } => false,
            TabContent::ActiveDataset { .. } => {
                active_session.is_some_and(|s| s.annotations().has_unsaved_changes())
            }
            TabContent::DormantDataset { parked, .. } => parked.has_unsaved_changes(),
        }
    }

    pub(crate) fn matches_dataset(&self, canonical: &Path, pkg_id: Option<Uuid>) -> bool {
        match &self.content {
            TabContent::Start { .. } => false,
            TabContent::ActiveDataset {
                canonical_path,
                package_id,
                ..
            } => canonical_path == canonical || pkg_id.is_some_and(|id| id == *package_id),
            TabContent::DormantDataset {
                canonical_path,
                parked,
                ..
            } => canonical_path == canonical || pkg_id.is_some_and(|id| id == parked.package_id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabBarAction {
    Select(usize),
    Close(usize),
    NewTab,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingTabOp {
    SwitchTo(u64),
    NewTab,
    OpenInNewTab(PathBuf),
    CloseTab(u64),
    QuitApp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabConfirmReason {
    CancelPreprocessing,
    DiscardPendingPackage,
    CancelFill,
    ClearUndoRedo,
    DiscardUnsaved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TabConfirmModal {
    pub op: PendingTabOp,
    pub reason: TabConfirmReason,
}

#[derive(Debug, Clone)]
pub(crate) struct DuplicateNotice {
    pub dataset_name: String,
    pub existing_tab_id: u64,
}

pub(crate) fn canonical_or_raw(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn show_tab_bar(
    ui: &mut egui::Ui,
    tabs: &[TabEntry],
    active_idx: usize,
    active_session: Option<&ViewerSession>,
    pal: &UiPalette,
) -> Option<TabBarAction> {
    let mut action = None;
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        let plus_w = 28.0;
        let scroll_w = (ui.available_width() - plus_w - 6.0).max(80.0);
        ui.allocate_ui_with_layout(
            Vec2::new(scroll_w, 26.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("dataset-tab-strip")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (idx, tab) in tabs.iter().enumerate() {
                                ui.push_id(tab.id, |ui| {
                                    let is_active = idx == active_idx;
                                    let dirty = tab.has_unsaved_changes(if is_active {
                                        active_session
                                    } else {
                                        None
                                    });
                                    let base_title = tab.title();
                                    let label = if tab.is_preprocessing() {
                                        format!("{base_title} …")
                                    } else if dirty {
                                        format!("{base_title}*")
                                    } else {
                                        base_title
                                    };
                                    let bg = if is_active {
                                        pal.highlight
                                    } else {
                                        pal.control
                                    };
                                    let border = if is_active { pal.indicator } else { pal.border };
                                    egui::Frame::new()
                                        .fill(bg)
                                        .stroke(Stroke::new(1.0, border))
                                        .corner_radius(CornerRadius::same(3))
                                        .inner_margin(egui::Margin::symmetric(8, 2))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                let txt = if is_active {
                                                    semibold_text(&label, 12.0)
                                                        .color(pal.text_primary)
                                                } else {
                                                    RichText::new(&label)
                                                        .size(12.0)
                                                        .color(pal.text_secondary)
                                                };
                                                let lbl_resp = ui.add(
                                                    egui::Label::new(txt).sense(Sense::click()),
                                                );
                                                if lbl_resp.clicked() && !is_active {
                                                    action = Some(TabBarAction::Select(idx));
                                                }
                                                if icon_button(
                                                    ui,
                                                    Icon::Close,
                                                    16.0,
                                                    false,
                                                    true,
                                                    &format!("Close {}", tab.title()),
                                                )
                                                .clicked()
                                                {
                                                    action = Some(TabBarAction::Close(idx));
                                                }
                                            });
                                        });
                                });
                            }
                        });
                    });
            },
        );
        if icon_button(ui, Icon::Plus, 24.0, false, true, "New tab").clicked() {
            action = Some(TabBarAction::NewTab);
        }
    });
    action
}

pub(crate) fn show_tab_confirm_modal(
    ctx: &egui::Context,
    modal: &mut Option<TabConfirmModal>,
) -> (Option<TabConfirmModal>, bool) {
    let Some(conf) = modal.clone() else {
        return (None, false);
    };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        *modal = None;
        return (None, true);
    }
    let mut confirmed = None;
    let mut close = false;
    let (title, prompt, confirm_lbl) = match (&conf.op, conf.reason) {
        (PendingTabOp::QuitApp, TabConfirmReason::CancelPreprocessing) => (
            "Cancel preprocessing",
            "Quitting will cancel the running dataset preprocessing. Continue?",
            "Cancel & Quit",
        ),
        (PendingTabOp::CloseTab(_), TabConfirmReason::CancelPreprocessing) => (
            "Cancel preprocessing",
            "Closing this tab will cancel the running dataset preprocessing. Continue?",
            "Cancel & Close",
        ),
        (_, TabConfirmReason::CancelPreprocessing) => (
            "Cancel preprocessing",
            "Switching tabs will cancel the running dataset preprocessing. Continue?",
            "Cancel & Switch",
        ),
        (PendingTabOp::QuitApp, TabConfirmReason::DiscardPendingPackage) => (
            "Unreviewed package warnings",
            "Quitting will discard the unreviewed packaged dataset. Continue?",
            "Discard & Quit",
        ),
        (PendingTabOp::CloseTab(_), TabConfirmReason::DiscardPendingPackage) => (
            "Unreviewed package warnings",
            "Closing this tab will discard the unreviewed packaged dataset. Continue?",
            "Discard & Close",
        ),
        (_, TabConfirmReason::DiscardPendingPackage) => (
            "Unreviewed package warnings",
            "Leaving this tab will discard the unreviewed packaged dataset. Continue?",
            "Discard & Switch",
        ),
        (PendingTabOp::QuitApp, TabConfirmReason::CancelFill) => (
            "Cancel Connected Fill",
            "Quitting will cancel the running Connected Fill. Continue?",
            "Cancel & Quit",
        ),
        (PendingTabOp::CloseTab(_), TabConfirmReason::CancelFill) => (
            "Cancel Connected Fill",
            "Closing this tab will cancel the running Connected Fill. Continue?",
            "Cancel & Close",
        ),
        (_, TabConfirmReason::CancelFill) => (
            "Cancel Connected Fill",
            "Switching tabs will cancel the running Connected Fill. Continue?",
            "Cancel & Switch",
        ),
        (_, TabConfirmReason::ClearUndoRedo) => (
            "Clear undo history",
            "Switching tabs will clear in-memory undo/redo history (annotations remain saved in this tab). Continue?",
            "Switch Tab",
        ),
        (PendingTabOp::QuitApp, TabConfirmReason::DiscardUnsaved) => (
            "Unsaved changes",
            "Discard unsaved annotation changes and quit?",
            "Quit",
        ),
        (_, TabConfirmReason::DiscardUnsaved) => (
            "Unsaved changes",
            "Discard unsaved annotation changes and close tab?",
            "Discard",
        ),
    };

    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(prompt);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button(confirm_lbl).clicked() {
                    confirmed = Some(conf.clone());
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });

    if close {
        *modal = None;
    }
    (confirmed, false)
}

pub(crate) fn show_duplicate_notice(
    ctx: &egui::Context,
    notice: &mut Option<DuplicateNotice>,
    pal: &UiPalette,
) -> Option<u64> {
    let cur = notice.clone()?;
    let mut switch_to = None;
    let mut dismiss = false;
    egui::Area::new(egui::Id::unique("duplicate-dataset-notice"))
        .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -56.0])
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(pal.surface)
                .stroke(Stroke::new(1.0, pal.warn))
                .corner_radius(CornerRadius::same(4))
                .inner_margin(egui::Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            pal.warn,
                            format!("This dataset is already open ({})", cur.dataset_name),
                        );
                        if ui.button("Switch to tab").clicked() {
                            switch_to = Some(cur.existing_tab_id);
                            dismiss = true;
                        }
                        if icon_button(ui, Icon::Close, 20.0, false, true, "Dismiss").clicked() {
                            dismiss = true;
                        }
                    });
                });
        });
    if dismiss {
        *notice = None;
    }
    switch_to
}
