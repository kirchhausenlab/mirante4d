use crate::controls_modal::show_controls_window;
use crate::set_measurements_modal::show_set_measurements_modal;
use crate::theme::{UiPalette, semibold_text};
use crate::tooltips::{
    tip_button, tip_checkbox, tip_combo_box, tip_drag_value, tip_hyperlink_to,
    tip_text_edit_singleline,
};
use crate::widgets::{segmented_button, selectable_value_item};
use egui::RichText;
use m4d_annotations::TiffExportLayout;
use m4d_viewer::{ChannelSelection, ViewerCommand, ViewerSession};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TiffTimeScope {
    Current,
    All,
    Range,
}

pub struct ExportTiffModal {
    pub seg_channel_id: u32,
    pub layout: TiffExportLayout,
    pub scope: TiffTimeScope,
    pub first_t: u32,
    pub last_t: u32,
}

pub struct ImportFromSegModal {
    pub seg_channel_id: u32,
    pub full_channel: bool,
    pub selected_labels: HashSet<u16>,
    pub target_name: String,
}

pub struct CopySegModal {
    pub src_channel_id: u32,
    pub new_name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmAction {
    ClearAllSeg(u32),
    ClearAllTracks(u32),
    ClearAllRois,
    RemoveSegChannel(u32),
    RemoveTrackChannel(u32),
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ControlsTab {
    #[default]
    Desktop,
    VirtualReality,
}

#[derive(Default)]
pub struct ModalState {
    pub show_controls: bool,
    pub controls_tab: ControlsTab,
    pub show_about: bool,
    pub set_measurements_open: bool,
    pub copy_seg: Option<CopySegModal>,
    pub export_tiff: Option<ExportTiffModal>,
    pub import_from_seg: Option<ImportFromSegModal>,
    pub confirm: Option<ConfirmAction>,
}

impl ModalState {
    pub fn has_blocking_modal(&self) -> bool {
        self.copy_seg.is_some()
            || self.export_tiff.is_some()
            || self.import_from_seg.is_some()
            || self.confirm.is_some()
            || self.set_measurements_open
    }

    pub fn dismiss_blocking_on_escape(&mut self, ctx: &egui::Context) -> bool {
        if !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return false;
        }
        let dismissed = self.export_tiff.take().is_some()
            || self.copy_seg.take().is_some()
            || self.import_from_seg.take().is_some()
            || self.confirm.take().is_some()
            || self.set_measurements_open;
        if dismissed {
            self.set_measurements_open = false;
        }
        dismissed
    }

    pub fn dismiss_non_blocking_on_escape(&mut self) -> bool {
        let dismissed = self.show_controls || self.show_about;
        self.show_controls = false;
        self.show_about = false;
        dismissed
    }
}

pub enum ModalOutput {
    ExportTiffPickFile {
        seg_channel_id: u32,
        first_t: u32,
    },
    ExportTiffPickDir {
        seg_channel_id: u32,
        first_t: u32,
        last_t: u32,
        layout: TiffExportLayout,
    },
    SelectDynamicTab,
}

pub fn show_modals(
    ctx: &egui::Context,
    modals: &mut ModalState,
    session: &mut ViewerSession,
    status_error: &mut Option<String>,
) -> Option<ModalOutput> {
    let mut output = None;

    let blocking = modals.has_blocking_modal();
    if modals.show_controls {
        show_controls_window(
            ctx,
            &mut modals.show_controls,
            &mut modals.controls_tab,
            !blocking,
        );
    }

    if modals.show_about {
        let mut open = modals.show_about;
        egui::Window::new("About Mirante4D")
            .open(&mut open)
            .order(egui::Order::Middle)
            .enabled(!blocking)
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                let pal = UiPalette::from_visuals(ui.visuals());
                ui.label(semibold_text("Mirante4D", 18.0).color(pal.text_primary));
                ui.label(
                    RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                        .color(pal.text_secondary),
                );
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label("Developed by ");
                    tip_hyperlink_to(
                        ui,
                        "Jose Inacio Costa-Filho",
                        "https://github.com/josedacostafilho",
                        "Open author GitHub profile",
                    );
                    ui.label(" in the ");
                    tip_hyperlink_to(
                        ui,
                        "Kirchhausen Lab",
                        "https://kirchhausen.hms.harvard.edu/",
                        "Open Kirchhausen Lab website",
                    );
                    ui.label(".");
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label("Source code on ");
                    tip_hyperlink_to(
                        ui,
                        "GitHub",
                        "https://github.com/kirchhausenlab/mirante4d",
                        "Open Mirante4D source repository on GitHub",
                    );
                    ui.label(".");
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label("If you use Mirante4D in academic work, please cite ");
                    tip_hyperlink_to(
                        ui,
                        "SpatialDINO",
                        "https://www.biorxiv.org/content/10.64898/2025.12.31.697247v2",
                        "Open SpatialDINO citation preprint",
                    );
                    ui.label(".");
                });
            });
        modals.show_about = open;
    }

    if modals.set_measurements_open {
        let mut cfg = session.annotations().measure_config.clone();
        show_set_measurements_modal(ctx, &mut modals.set_measurements_open, &mut cfg);
        session.annotations_mut().measure_config = cfg;
    }

    if let Some(mut modal) = modals.copy_seg.take() {
        let mut keep = true;
        egui::Window::new("Copy segmentation")
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    tip_text_edit_singleline(
                        ui,
                        &mut modal.new_name,
                        |te| te,
                        "Name for the editable copy of the segmentation channel",
                    );
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if tip_button(ui, "Copy", "Create an editable copy with this name").clicked()
                        && !modal.new_name.trim().is_empty()
                    {
                        match session
                            .annotations_mut()
                            .copy_seg_channel(modal.src_channel_id, modal.new_name.trim())
                        {
                            Ok(ch) => {
                                session.dispatch(ViewerCommand::SetSelection(
                                    ChannelSelection::Segmentation(ch.id),
                                ));
                                session.mark_all_dirty();
                                output = Some(ModalOutput::SelectDynamicTab);
                            }
                            Err(err) => {
                                *status_error = Some(format!("Copy segmentation failed: {err}"));
                            }
                        }
                        keep = false;
                    }
                    if tip_button(ui, "Cancel", "Close without copying").clicked() {
                        keep = false;
                    }
                });
            });
        if keep {
            modals.copy_seg = Some(modal);
        }
    }

    if let Some(mut modal) = modals.export_tiff.take() {
        let mut keep = true;
        let t_count = session.manifest().timepoint_count;
        let cur_t = session.state().timepoint;
        egui::Window::new("Export segmentation TIFF")
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Format");
                    if segmented_button(
                        ui,
                        "3D stack",
                        modal.layout == TiffExportLayout::Stack3D,
                        84.0,
                        "Write one multi-page 3D TIFF per timepoint",
                    )
                    .clicked()
                    {
                        modal.layout = TiffExportLayout::Stack3D;
                    }
                    if segmented_button(
                        ui,
                        "2D slices",
                        modal.layout == TiffExportLayout::Slices2D,
                        84.0,
                        "Write one 2D TIFF file per Z slice",
                    )
                    .clicked()
                    {
                        modal.layout = TiffExportLayout::Slices2D;
                    }
                });
                if t_count > 1 {
                    ui.horizontal(|ui| {
                        ui.label("Timepoints");
                        if segmented_button(
                            ui,
                            "Current T",
                            modal.scope == TiffTimeScope::Current,
                            76.0,
                            "Export only the current timepoint",
                        )
                        .clicked()
                        {
                            modal.scope = TiffTimeScope::Current;
                        }
                        if segmented_button(
                            ui,
                            "All T",
                            modal.scope == TiffTimeScope::All,
                            56.0,
                            "Export every timepoint",
                        )
                        .clicked()
                        {
                            modal.scope = TiffTimeScope::All;
                        }
                        if segmented_button(
                            ui,
                            "Range",
                            modal.scope == TiffTimeScope::Range,
                            60.0,
                            "Export a specific range of timepoints",
                        )
                        .clicked()
                        {
                            modal.scope = TiffTimeScope::Range;
                        }
                    });
                    if modal.scope == TiffTimeScope::Range {
                        let mut first_1 = (modal.first_t + 1).clamp(1, t_count);
                        let mut last_1 = (modal.last_t + 1).clamp(1, t_count);
                        ui.horizontal(|ui| {
                            ui.label("First T");
                            if tip_drag_value(
                                ui,
                                &mut first_1,
                                |dv| dv.range(1..=t_count),
                                "First timepoint to export (1-based)",
                            )
                            .changed()
                            {
                                modal.first_t = first_1.saturating_sub(1);
                            }
                            ui.label("Last T");
                            if tip_drag_value(
                                ui,
                                &mut last_1,
                                |dv| dv.range(1..=t_count),
                                "Last timepoint to export (1-based)",
                            )
                            .changed()
                            {
                                modal.last_t = last_1.saturating_sub(1);
                            }
                        });
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if tip_button(ui, "Export...", "Choose output location and export TIFF")
                        .clicked()
                    {
                        let (first_t, last_t) = match modal.scope {
                            TiffTimeScope::Current => (cur_t, cur_t),
                            TiffTimeScope::All => (0, t_count.saturating_sub(1)),
                            TiffTimeScope::Range => (
                                modal.first_t.min(modal.last_t),
                                modal.first_t.max(modal.last_t),
                            ),
                        };
                        if modal.layout == TiffExportLayout::Stack3D && first_t == last_t {
                            output = Some(ModalOutput::ExportTiffPickFile {
                                seg_channel_id: modal.seg_channel_id,
                                first_t,
                            });
                        } else {
                            output = Some(ModalOutput::ExportTiffPickDir {
                                seg_channel_id: modal.seg_channel_id,
                                first_t,
                                last_t,
                                layout: modal.layout,
                            });
                        }
                        keep = false;
                    }
                    if tip_button(ui, "Cancel", "Cancel TIFF export").clicked() {
                        keep = false;
                    }
                });
            });
        if keep {
            modals.export_tiff = Some(modal);
        }
    }

    if let Some(mut modal) = modals.import_from_seg.take() {
        let mut keep = true;
        let seg_channels = session.annotations().seg_channels();
        egui::Window::new("Import from segmentation")
            .order(egui::Order::Foreground)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let prev_src_id = modal.seg_channel_id;
                let prev_name = seg_channels
                    .iter()
                    .find(|c| c.id == prev_src_id)
                    .map(|c| c.name.as_str())
                    .unwrap_or("Segmentation");
                ui.horizontal(|ui| {
                    ui.label("Source");
                    tip_combo_box(
                        ui,
                        "imp-seg-src",
                        prev_name,
                        None,
                        "Segmentation channel to convert into tracks",
                        |ui| {
                            for sc in &seg_channels {
                                let tip = format!("Use segmentation channel {}", sc.name);
                                selectable_value_item(
                                    ui,
                                    &mut modal.seg_channel_id,
                                    sc.id,
                                    &sc.name,
                                    &tip,
                                );
                            }
                        },
                    );
                });
                let cur_name = seg_channels
                    .iter()
                    .find(|c| c.id == modal.seg_channel_id)
                    .map(|c| c.name.as_str())
                    .unwrap_or("Segmentation");
                if modal.seg_channel_id != prev_src_id {
                    modal.selected_labels = session
                        .annotations()
                        .seg()
                        .and_then(|s| s.list_labels(modal.seg_channel_id).ok())
                        .unwrap_or_default()
                        .into_iter()
                        .map(|l| l.label_id)
                        .collect();
                    let prev_default = format!("{prev_name} Tracks");
                    if modal.target_name.trim().is_empty() || modal.target_name == prev_default {
                        modal.target_name = format!("{cur_name} Tracks");
                    }
                }
                ui.horizontal(|ui| {
                    ui.label("Target name");
                    tip_text_edit_singleline(
                        ui,
                        &mut modal.target_name,
                        |te| te,
                        "Name for the newly created tracks channel",
                    );
                });
                ui.horizontal(|ui| {
                    if segmented_button(
                        ui,
                        "Full channel",
                        modal.full_channel,
                        104.0,
                        "Convert all labels in the segmentation channel into tracks",
                    )
                    .clicked()
                    {
                        modal.full_channel = true;
                    }
                    if segmented_button(
                        ui,
                        "Selected labels",
                        !modal.full_channel,
                        112.0,
                        "Convert only the checked labels below into tracks",
                    )
                    .clicked()
                    {
                        modal.full_channel = false;
                    }
                });
                if !modal.full_channel {
                    let labels = session
                        .annotations()
                        .seg()
                        .and_then(|s| s.list_labels(modal.seg_channel_id).ok())
                        .unwrap_or_default();
                    egui::ScrollArea::vertical()
                        .max_height(160.0)
                        .show(ui, |ui| {
                            for lbl in &labels {
                                let mut checked = modal.selected_labels.contains(&lbl.label_id);
                                let tip = format!("Include label {} in imported tracks", lbl.name);
                                if tip_checkbox(
                                    ui,
                                    &mut checked,
                                    format!("#{} {}", lbl.label_id, lbl.name),
                                    &tip,
                                )
                                .changed()
                                {
                                    if checked {
                                        modal.selected_labels.insert(lbl.label_id);
                                    } else {
                                        modal.selected_labels.remove(&lbl.label_id);
                                    }
                                }
                            }
                        });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if tip_button(
                        ui,
                        "Import",
                        "Create tracks channel from segmentation centroids",
                    )
                    .clicked()
                    {
                        let filter = (!modal.full_channel).then_some(&modal.selected_labels);
                        let name = if modal.target_name.trim().is_empty() {
                            format!("{cur_name} Tracks")
                        } else {
                            modal.target_name.trim().to_string()
                        };
                        match session.annotations_mut().convert_seg_to_tracks(
                            modal.seg_channel_id,
                            &name,
                            filter,
                        ) {
                            Ok(_) => {
                                if let Some(tid) = session.annotations().active_track_channel {
                                    session.dispatch(ViewerCommand::SetSelection(
                                        ChannelSelection::Tracks(tid),
                                    ));
                                }
                                session.mark_all_dirty();
                                output = Some(ModalOutput::SelectDynamicTab);
                            }
                            Err(err) => {
                                *status_error =
                                    Some(format!("Import from segmentation failed: {err}"));
                            }
                        }
                        keep = false;
                    }
                    if tip_button(ui, "Cancel", "Close without importing tracks").clicked() {
                        keep = false;
                    }
                });
            });
        if keep {
            modals.import_from_seg = Some(modal);
        }
    }

    if let Some(conf) = modals.confirm {
        show_confirm_modal(ctx, &mut modals.confirm, conf, session, status_error);
    }

    output
}

fn show_confirm_modal(
    ctx: &egui::Context,
    slot: &mut Option<ConfirmAction>,
    conf: ConfirmAction,
    session: &mut ViewerSession,
    status_error: &mut Option<String>,
) {
    let spec = match conf {
        ConfirmAction::ClearAllSeg(_) => Some((
            "Clear all labels",
            "Delete all labels and voxels in this channel?".to_string(),
            "Clear all",
            "Permanently clear all labels in this channel",
        )),
        ConfirmAction::ClearAllTracks(_) => Some((
            "Clear all objects",
            "Delete all objects and points in this channel?".to_string(),
            "Clear all",
            "Permanently clear all objects in this channel",
        )),
        ConfirmAction::ClearAllRois => Some((
            "Clear all ROIs",
            "Delete all unlocked ROIs from ROI Manager?".to_string(),
            "Clear all",
            "Permanently clear all unlocked ROIs",
        )),
        ConfirmAction::RemoveSegChannel(ch_id) => session
            .annotations()
            .seg_channels()
            .into_iter()
            .find(|c| c.id == ch_id)
            .map(|c| {
                (
                    "Remove segmentation channel",
                    format!("Remove segmentation channel \"{}\"?", c.name),
                    "Remove",
                    "Permanently remove this segmentation channel",
                )
            }),
        ConfirmAction::RemoveTrackChannel(ch_id) => session
            .annotations()
            .track_channels()
            .into_iter()
            .find(|c| c.id == ch_id)
            .map(|c| {
                (
                    "Remove tracks channel",
                    format!("Remove tracks channel \"{}\"?", c.name),
                    "Remove",
                    "Permanently remove this tracks channel",
                )
            }),
    };
    let Some((title, prompt, confirm_lbl, confirm_tip)) = spec else {
        *slot = None;
        return;
    };

    let mut close = false;
    egui::Window::new(title)
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(prompt);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if tip_button(ui, confirm_lbl, confirm_tip).clicked() {
                    match conf {
                        ConfirmAction::ClearAllSeg(ch_id) => {
                            if let Err(err) = session
                                .annotations_mut()
                                .clear_all_labels_for_channel(ch_id)
                            {
                                *status_error = Some(format!("Failed to clear labels: {err}"));
                            }
                            session.mark_all_dirty();
                        }
                        ConfirmAction::ClearAllTracks(ch_id) => {
                            if let Some(tracks) = session.annotations_mut().tracks_mut() {
                                if let Err(err) = tracks.clear_all_tracks(ch_id) {
                                    *status_error = Some(format!("Failed to clear objects: {err}"));
                                } else {
                                    let ann = session.annotations_mut();
                                    if ann.active_track_channel == Some(ch_id) {
                                        ann.active_track_id = None;
                                        ann.hovered_track_id = None;
                                    }
                                    if let Some((drag_tid, _, _)) = ann.drag_track_override
                                        && ann.track_record(drag_tid).is_none()
                                    {
                                        ann.drag_track_override = None;
                                    }
                                    session.mark_all_dirty();
                                }
                            }
                        }
                        ConfirmAction::ClearAllRois => {
                            if let Some(store) = session.annotations_mut().rois_mut() {
                                if let Err(err) = store.clear_unlocked() {
                                    *status_error = Some(format!("Failed to clear ROIs: {err}"));
                                } else {
                                    session.mark_all_dirty();
                                }
                            }
                        }
                        ConfirmAction::RemoveSegChannel(ch_id) => {
                            if let Err(err) = session.delete_seg_channel(ch_id) {
                                *status_error = Some(format!("Failed to remove channel: {err}"));
                            }
                        }
                        ConfirmAction::RemoveTrackChannel(ch_id) => {
                            if let Err(err) = session.delete_track_channel(ch_id) {
                                *status_error = Some(format!("Failed to remove channel: {err}"));
                            }
                        }
                    }
                    close = true;
                }
                if tip_button(ui, "Cancel", "Cancel without making changes").clicked() {
                    close = true;
                }
            });
        });
    if close {
        *slot = None;
    }
}
