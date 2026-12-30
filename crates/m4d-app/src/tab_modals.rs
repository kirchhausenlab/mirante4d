use crate::icons::{Icon, icon_button};
use crate::tabs::{DuplicateNotice, PendingTabOp, TabConfirmModal, TabConfirmReason};
use crate::theme::UiPalette;
use crate::tooltips::tip_button;
use egui::{CornerRadius, Stroke};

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
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(prompt);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if tip_button(ui, confirm_lbl, "Confirm and continue").clicked() {
                    confirmed = Some(conf.clone());
                    close = true;
                }
                if tip_button(ui, "Cancel", "Cancel and stay on current tab").clicked() {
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
                        if tip_button(
                            ui,
                            "Switch to tab",
                            "Activate the tab where this dataset is already open",
                        )
                        .clicked()
                        {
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
