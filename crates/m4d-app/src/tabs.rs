use crate::app::SidebarTab;
use crate::close_modal::TabUnsavedFlags;
use crate::icons::{Icon, icon_button, paint_icon, toolbar_icon_button};
use crate::import_state::ImportWizardState;
use crate::start_ui::OpenDatasetState;
use crate::theme::{UiPalette, semibold_family};
use crate::viewer_bar::{measure_text_width, truncate_to_width};
use egui::{Align2, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use m4d_format::TempPackageGuard;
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
        temp_guard: Option<TempPackageGuard>,
        suggested_save_dir: Option<PathBuf>,
    },
    DormantDataset {
        canonical_path: PathBuf,
        parked: Box<ParkedSession>,
        sidebar_tab: SidebarTab,
        temp_guard: Option<TempPackageGuard>,
        suggested_save_dir: Option<PathBuf>,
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

    pub(crate) fn is_temporary(&self) -> bool {
        match &self.content {
            TabContent::ActiveDataset { temp_guard, .. }
            | TabContent::DormantDataset { temp_guard, .. } => temp_guard.is_some(),
            TabContent::Start { .. } => false,
        }
    }

    pub(crate) fn unsaved_flags(&self, active_session: Option<&ViewerSession>) -> TabUnsavedFlags {
        match &self.content {
            TabContent::Start { .. } => TabUnsavedFlags::default(),
            TabContent::ActiveDataset { temp_guard, .. } => TabUnsavedFlags {
                is_temp: temp_guard.is_some(),
                seg_dirty: active_session.is_some_and(|s| s.annotations().has_unsaved_seg()),
                tracks_dirty: active_session.is_some_and(|s| s.annotations().has_unsaved_tracks()),
            },
            TabContent::DormantDataset {
                parked, temp_guard, ..
            } => TabUnsavedFlags {
                is_temp: temp_guard.is_some(),
                seg_dirty: parked.has_unsaved_seg(),
                tracks_dirty: parked.has_unsaved_tracks(),
            },
        }
    }

    pub(crate) fn has_unsaved_changes(&self, active_session: Option<&ViewerSession>) -> bool {
        self.unsaved_flags(active_session).any_annotations()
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
    CancelMorph,
    ClearUndoRedo,
    UnsavedWork,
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
    let tab_h = 26.0;
    let close_w = 22.0;
    let label_font = FontId::new(12.0, semibold_family());
    ui.horizontal(|ui| {
        ui.set_height(28.0);
        ui.spacing_mut().item_spacing.x = 5.0;
        let plus_w = 26.0;
        let scroll_w = (ui.available_width() - plus_w - 6.0).max(80.0);
        ui.allocate_ui_with_layout(
            Vec2::new(scroll_w, 28.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("dataset-tab-strip")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(tab_h);
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for (idx, tab) in tabs.iter().enumerate() {
                                let is_active = idx == active_idx;
                                let is_temp = tab.is_temporary();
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
                                    base_title.clone()
                                };
                                let temp_icon_w = if is_temp { 15.0 } else { 0.0 };
                                let label_w = measure_text_width(ui.painter(), &label, &label_font)
                                    .clamp(42.0, 180.0);
                                let tab_w = 9.0 + temp_icon_w + label_w + 4.0 + close_w;
                                let (_, tab_rect) = ui.allocate_space(Vec2::new(tab_w, tab_h));
                                let id = ui.scope_id().with(("dataset-tab", tab.id));

                                let close_rect = Rect::from_min_max(
                                    Pos2::new(tab_rect.right() - close_w, tab_rect.top()),
                                    tab_rect.max,
                                );
                                let body_rect = Rect::from_min_max(
                                    tab_rect.min,
                                    Pos2::new(close_rect.left(), tab_rect.bottom()),
                                );

                                let body_resp =
                                    ui.interact(body_rect, id.with("body"), Sense::click());
                                body_resp.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::Tab, true, &base_title)
                                });
                                let close_tip = format!("Close {base_title}");
                                let close_resp =
                                    ui.interact(close_rect, id.with("close"), Sense::click());
                                close_resp.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::Role::Button, true, &close_tip)
                                });

                                if ui.is_rect_visible(tab_rect) {
                                    let painter = ui.painter();
                                    let bg = if is_active {
                                        pal.highlight
                                    } else if body_resp.hovered() {
                                        pal.control_hover
                                    } else {
                                        pal.control
                                    };
                                    let border = if is_active {
                                        pal.indicator
                                    } else if body_resp.hovered() || close_resp.hovered() {
                                        pal.border_strong
                                    } else {
                                        pal.border
                                    };
                                    painter.rect_filled(tab_rect, CornerRadius::same(3), bg);
                                    if close_resp.hovered() {
                                        painter.rect_filled(
                                            close_rect.shrink2(Vec2::new(1.0, 1.0)),
                                            CornerRadius::same(2),
                                            pal.control_hover,
                                        );
                                    }
                                    painter.rect_stroke(
                                        tab_rect,
                                        CornerRadius::same(3),
                                        Stroke::new(1.0, border),
                                        StrokeKind::Inside,
                                    );
                                    if is_active {
                                        let bar = Rect::from_min_max(
                                            Pos2::new(
                                                tab_rect.left() + 1.0,
                                                tab_rect.bottom() - 2.0,
                                            ),
                                            Pos2::new(tab_rect.right() - 1.0, tab_rect.bottom()),
                                        );
                                        painter.rect_filled(bar, 0.0, pal.indicator);
                                    }
                                    if is_temp {
                                        paint_icon(
                                            painter,
                                            Rect::from_center_size(
                                                Pos2::new(
                                                    tab_rect.left() + 13.0,
                                                    tab_rect.center().y,
                                                ),
                                                Vec2::splat(11.0),
                                            ),
                                            Icon::Temp,
                                            pal.warn,
                                        );
                                    }
                                    let (shown, _) =
                                        truncate_to_width(painter, &label, &label_font, label_w);
                                    let txt_left = tab_rect.left() + 9.0 + temp_icon_w;
                                    let txt_rect = Rect::from_min_max(
                                        Pos2::new(txt_left, tab_rect.top()),
                                        Pos2::new(txt_left + label_w + 1.0, tab_rect.bottom()),
                                    );
                                    let fg = if is_active {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    };
                                    ui.painter_at(txt_rect).text(
                                        Pos2::new(txt_rect.left(), tab_rect.center().y),
                                        Align2::LEFT_CENTER,
                                        &shown,
                                        label_font.clone(),
                                        fg,
                                    );
                                    let close_fg = if close_resp.hovered() {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    };
                                    paint_icon(
                                        painter,
                                        Rect::from_center_size(
                                            close_rect.center(),
                                            Vec2::splat(10.0),
                                        ),
                                        Icon::Close,
                                        close_fg,
                                    );
                                }

                                let hover_tip = if is_temp {
                                    format!("{base_title} (Temporary)")
                                } else {
                                    base_title.clone()
                                };
                                if body_resp.on_hover_text(hover_tip).clicked() && !is_active {
                                    action = Some(TabBarAction::Select(idx));
                                }
                                if close_resp.on_hover_text(close_tip).clicked() {
                                    action = Some(TabBarAction::Close(idx));
                                }
                            }
                        });
                    });
            },
        );
        if toolbar_icon_button(ui, Icon::Plus, tab_h, false, true, "New tab").clicked() {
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
        (PendingTabOp::QuitApp, TabConfirmReason::CancelMorph) => (
            "Cancel Morphology",
            "Quitting will cancel the running morphology operation. Continue?",
            "Cancel & Quit",
        ),
        (PendingTabOp::CloseTab(_), TabConfirmReason::CancelMorph) => (
            "Cancel Morphology",
            "Closing this tab will cancel the running morphology operation. Continue?",
            "Cancel & Close",
        ),
        (_, TabConfirmReason::CancelMorph) => (
            "Cancel Morphology",
            "Switching tabs will cancel the running morphology operation. Continue?",
            "Cancel & Switch",
        ),
        (_, TabConfirmReason::ClearUndoRedo) => (
            "Clear undo history",
            "Switching tabs will clear in-memory undo/redo history (annotations remain saved in this tab). Continue?",
            "Switch Tab",
        ),
        (_, TabConfirmReason::UnsavedWork) => return (None, false),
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
