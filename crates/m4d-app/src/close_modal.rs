use crate::tabs::PendingTabOp;
use crate::theme::{UiPalette, semibold_text};
use crate::tooltips::tip_button;
use egui::RichText;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TabUnsavedFlags {
    pub is_temp: bool,
    pub seg_dirty: bool,
    pub tracks_dirty: bool,
    pub rois_dirty: bool,
}

impl TabUnsavedFlags {
    pub(crate) fn any(self) -> bool {
        self.is_temp || self.seg_dirty || self.tracks_dirty || self.rois_dirty
    }

    pub(crate) fn any_annotations(self) -> bool {
        self.seg_dirty || self.tracks_dirty || self.rois_dirty
    }
}

#[derive(Debug, Clone)]
pub(crate) struct UnsavedTabSummary {
    pub tab_id: u64,
    pub title: String,
    pub is_active: bool,
    pub flags: TabUnsavedFlags,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnsavedModalAction {
    SaveTempDataset(u64),
    SaveActiveSeg,
    SaveActiveTracks,
    SaveActiveRois,
    SwitchToTab(u64),
    DiscardAndProceed,
    Cancel,
}

pub(crate) fn show_unsaved_work_modal(
    ctx: &egui::Context,
    op: &PendingTabOp,
    summaries: &[UnsavedTabSummary],
    pal: &UiPalette,
) -> Option<UnsavedModalAction> {
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        return Some(UnsavedModalAction::Cancel);
    }

    let is_quit = matches!(op, PendingTabOp::QuitApp);
    let any_temp = summaries.iter().any(|s| s.flags.is_temp);
    let any_ann = summaries.iter().any(|s| s.flags.any_annotations());

    let title = match (any_temp, any_ann) {
        (true, true) => "Unsaved work",
        (true, false) => "Temporary dataset",
        (false, _) => "Unsaved changes",
    };

    let confirm_lbl = match (is_quit, any_temp, any_ann) {
        (false, false, _) => "Discard",
        (true, false, _) => "Quit",
        (false, true, false) => "Delete & Close",
        (true, true, false) => "Delete & Quit",
        (false, true, true) => "Discard all & Close",
        (true, true, true) => "Discard all & Quit",
    };

    let mut action = None;
    egui::Window::new(title)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .min_width(360.0)
        .max_width(480.0)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            if summaries.len() == 1 {
                let s = &summaries[0];
                if any_temp {
                    let msg = if is_quit {
                        format!(
                            "\"{}\" is a temporary dataset and will be deleted on quit.",
                            s.title
                        )
                    } else {
                        format!(
                            "\"{}\" is a temporary dataset and will be deleted when closed.",
                            s.title
                        )
                    };
                    ui.label(msg);
                    ui.add_space(6.0);
                } else {
                    let msg = if is_quit {
                        "Discard unsaved annotation changes and quit?"
                    } else {
                        "Discard unsaved annotation changes and close tab?"
                    };
                    ui.label(msg);
                    ui.add_space(6.0);
                }
                show_summary_rows(ui, s, pal, &mut action);
            } else {
                ui.label("The following tabs have unsaved work:");
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height(260.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (i, s) in summaries.iter().enumerate() {
                            if i > 0 {
                                ui.add_space(6.0);
                                ui.separator();
                                ui.add_space(4.0);
                            }
                            ui.push_id(s.tab_id, |ui| {
                                ui.label(semibold_text(&s.title, 13.0).color(pal.text_primary));
                                ui.add_space(2.0);
                                show_summary_rows(ui, s, pal, &mut action);
                            });
                        }
                    });
            }

            ui.add_space(10.0);
            let confirm_tip = if is_quit {
                "Discard unsaved work and quit Mirante4D"
            } else {
                "Discard unsaved work and close tab"
            };
            ui.horizontal(|ui| {
                if tip_button(ui, confirm_lbl, confirm_tip).clicked() {
                    action = Some(UnsavedModalAction::DiscardAndProceed);
                }
                if tip_button(ui, "Cancel", "Cancel and keep current tabs open").clicked() {
                    action = Some(UnsavedModalAction::Cancel);
                }
            });
        });

    action
}

fn show_summary_rows(
    ui: &mut egui::Ui,
    s: &UnsavedTabSummary,
    pal: &UiPalette,
    action: &mut Option<UnsavedModalAction>,
) {
    if s.flags.is_temp {
        ui.horizontal(|ui| {
            ui.label(RichText::new("• Temporary dataset (not saved)").color(pal.warn));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if tip_button(
                    ui,
                    "Save dataset...",
                    "Save this temporary dataset to a permanent .m4d folder",
                )
                .clicked()
                {
                    *action = Some(UnsavedModalAction::SaveTempDataset(s.tab_id));
                }
            });
        });
    }
    if s.flags.seg_dirty {
        ui.horizontal(|ui| {
            ui.label(RichText::new("• Unsaved segmentation").color(pal.text_primary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if s.is_active {
                    if tip_button(
                        ui,
                        "Save segmentation...",
                        "Export unsaved segmentation annotations",
                    )
                    .clicked()
                    {
                        *action = Some(UnsavedModalAction::SaveActiveSeg);
                    }
                } else if tip_button(ui, "Go to tab", "Switch to this tab to save annotations")
                    .clicked()
                {
                    *action = Some(UnsavedModalAction::SwitchToTab(s.tab_id));
                }
            });
        });
    }
    if s.flags.tracks_dirty {
        ui.horizontal(|ui| {
            ui.label(RichText::new("• Unsaved tracks").color(pal.text_primary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if s.is_active {
                    if tip_button(ui, "Save tracks...", "Export unsaved track annotations")
                        .clicked()
                    {
                        *action = Some(UnsavedModalAction::SaveActiveTracks);
                    }
                } else if tip_button(ui, "Go to tab", "Switch to this tab to save annotations")
                    .clicked()
                {
                    *action = Some(UnsavedModalAction::SwitchToTab(s.tab_id));
                }
            });
        });
    }
    if s.flags.rois_dirty {
        ui.horizontal(|ui| {
            ui.label(RichText::new("• Unsaved ROIs").color(pal.text_primary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if s.is_active {
                    if tip_button(ui, "Save ROIs...", "Export unsaved ROIs").clicked() {
                        *action = Some(UnsavedModalAction::SaveActiveRois);
                    }
                } else if tip_button(ui, "Go to tab", "Switch to this tab to save annotations")
                    .clicked()
                {
                    *action = Some(UnsavedModalAction::SwitchToTab(s.tab_id));
                }
            });
        });
    }
}
