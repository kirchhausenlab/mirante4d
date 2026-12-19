use crate::theme::{UiPalette, section_heading, semibold_text};
use crate::widgets::segmented_button;
use egui::{CornerRadius, RichText, Stroke};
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
    }

    pub fn dismiss_on_escape(&mut self, ctx: &egui::Context) -> bool {
        if !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return false;
        }
        let dismissed = self.export_tiff.take().is_some()
            || self.copy_seg.take().is_some()
            || self.import_from_seg.take().is_some()
            || self.confirm.take().is_some()
            || self.show_controls
            || self.show_about;
        if dismissed {
            self.show_controls = false;
            self.show_about = false;
        }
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

    if modals.show_controls {
        let mut open = modals.show_controls;
        egui::Window::new("Controls")
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_width(440.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                let pal = UiPalette::from_visuals(ui.visuals());
                let half_w = ((ui.available_width() - 4.0) * 0.5).max(100.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if segmented_button(
                        ui,
                        "Desktop",
                        modals.controls_tab == ControlsTab::Desktop,
                        half_w,
                    )
                    .clicked()
                    {
                        modals.controls_tab = ControlsTab::Desktop;
                    }
                    if segmented_button(
                        ui,
                        "Virtual Reality",
                        modals.controls_tab == ControlsTab::VirtualReality,
                        half_w,
                    )
                    .clicked()
                    {
                        modals.controls_tab = ControlsTab::VirtualReality;
                    }
                });
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .max_height(440.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| match modals.controls_tab {
                        ControlsTab::Desktop => {
                            let sections: [(&str, &[(&str, &str)]); 4] = [
                                (
                                    "3D Panel",
                                    &[
                                        ("Left-drag", "Rotate volume"),
                                        ("Shift + Left-drag", "Pan volume"),
                                        ("Wheel", "Zoom in / out"),
                                        ("Right-click", "Center on point"),
                                        ("W / S, A / D, Q / E", "Move camera"),
                                        ("Z / C", "Roll camera"),
                                    ],
                                ),
                                (
                                    "Slice Panels",
                                    &[
                                        ("Left-drag", "Pan slices"),
                                        ("Shift + Left-drag", "Oblique rotate slices"),
                                        ("Wheel / Shift + Wheel", "Step slice ±1 / ±10"),
                                        ("Ctrl + Wheel", "Zoom around pointer"),
                                        ("Right-click", "Center slices on point"),
                                    ],
                                ),
                                (
                                    "Annotations",
                                    &[
                                        ("Left-click", "Pick track"),
                                        ("Ctrl + Left-click / drag", "Apply active tool"),
                                        ("PageUp / PageDown", "Previous / next label or object"),
                                        ("Ctrl + Z / Ctrl + Shift + Z", "Undo / Redo"),
                                        ("Esc", "Cancel edit / switch to Hand tool"),
                                    ],
                                ),
                                (
                                    "General",
                                    &[
                                        ("Space", "Play / Stop"),
                                        ("← / →", "Previous / next timepoint"),
                                        ("1 – 8", "Select channel"),
                                        ("Ctrl + T / Ctrl + W", "New / close tab"),
                                    ],
                                ),
                            ];
                            draw_controls_sections(ui, &pal, "desktop-controls", &sections);
                        }
                        ControlsTab::VirtualReality => {
                            let sections: [(&str, &[(&str, &str)]); 3] = [
                                (
                                    "Volume & Slice",
                                    &[
                                        ("Hold Trigger", "Grab and rotate dataset"),
                                        ("Both Triggers", "Scale dataset"),
                                        ("Right Stick", "Move and turn"),
                                    ],
                                ),
                                (
                                    "Annotations",
                                    &[(
                                        "Trigger (tool active)",
                                        "Paint, erase, fill, pick, or place",
                                    )],
                                ),
                                (
                                    "Menu",
                                    &[
                                        ("Menu / Left Wrist", "Toggle in-headset menu"),
                                        ("Point + Trigger", "Interact with controls"),
                                    ],
                                ),
                            ];
                            draw_controls_sections(ui, &pal, "vr-controls", &sections);
                        }
                    });
            });
        modals.show_controls = open;
    }

    if modals.show_about {
        let mut open = modals.show_about;
        egui::Window::new("About Mirante4D")
            .open(&mut open)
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
                    ui.hyperlink_to(
                        "Jose Inacio Costa-Filho",
                        "https://github.com/josedacostafilho",
                    );
                    ui.label(" in the ");
                    ui.hyperlink_to("Kirchhausen Lab", "https://kirchhausen.hms.harvard.edu/");
                    ui.label(".");
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label("Source code on ");
                    ui.hyperlink_to("GitHub", "https://github.com/kirchhausenlab/mirante4d");
                    ui.label(".");
                });
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label("If you use Mirante4D in academic work, please cite ");
                    ui.hyperlink_to(
                        "SpatialDINO",
                        "https://www.biorxiv.org/content/10.64898/2025.12.31.697247v2",
                    );
                    ui.label(".");
                });
            });
        modals.show_about = open;
    }

    if let Some(mut modal) = modals.copy_seg.take() {
        let mut keep = true;
        egui::Window::new("Copy segmentation")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.text_edit_singleline(&mut modal.new_name);
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Copy").clicked() && !modal.new_name.trim().is_empty() {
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
                    if ui.button("Cancel").clicked() {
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
                        )
                        .clicked()
                        {
                            modal.scope = TiffTimeScope::Current;
                        }
                        if segmented_button(ui, "All T", modal.scope == TiffTimeScope::All, 56.0)
                            .clicked()
                        {
                            modal.scope = TiffTimeScope::All;
                        }
                        if segmented_button(ui, "Range", modal.scope == TiffTimeScope::Range, 60.0)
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
                            if ui
                                .add(egui::DragValue::new(&mut first_1).range(1..=t_count))
                                .changed()
                            {
                                modal.first_t = first_1.saturating_sub(1);
                            }
                            ui.label("Last T");
                            if ui
                                .add(egui::DragValue::new(&mut last_1).range(1..=t_count))
                                .changed()
                            {
                                modal.last_t = last_1.saturating_sub(1);
                            }
                        });
                    }
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Export...").clicked() {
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
                    if ui.button("Cancel").clicked() {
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
                    egui::ComboBox::from_id_salt("imp-seg-src")
                        .selected_text(prev_name)
                        .show_ui(ui, |ui| {
                            for sc in &seg_channels {
                                ui.selectable_value(&mut modal.seg_channel_id, sc.id, &sc.name);
                            }
                        });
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
                    ui.text_edit_singleline(&mut modal.target_name);
                });
                ui.horizontal(|ui| {
                    if segmented_button(ui, "Full channel", modal.full_channel, 104.0).clicked() {
                        modal.full_channel = true;
                    }
                    if segmented_button(ui, "Selected labels", !modal.full_channel, 112.0).clicked()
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
                                if ui
                                    .checkbox(
                                        &mut checked,
                                        format!("#{} {}", lbl.label_id, lbl.name),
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
                    if ui.button("Import").clicked() {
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
                    if ui.button("Cancel").clicked() {
                        keep = false;
                    }
                });
            });
        if keep {
            modals.import_from_seg = Some(modal);
        }
    }

    if let Some(conf) = modals.confirm {
        let mut close = false;
        let (title, prompt, confirm_lbl) = match conf {
            ConfirmAction::ClearAllSeg(_) => (
                "Clear all labels",
                "Delete all labels and voxels in this channel?",
                "Clear all",
            ),
            ConfirmAction::ClearAllTracks(_) => (
                "Clear all objects",
                "Delete all objects and points in this channel?",
                "Clear all",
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
                                        *status_error =
                                            Some(format!("Failed to clear objects: {err}"));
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
                        }
                        close = true;
                    }
                    if ui.button("Cancel").clicked() {
                        close = true;
                    }
                });
            });
        if close {
            modals.confirm = None;
        }
    }

    output
}

fn draw_controls_sections(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    id_prefix: &str,
    sections: &[(&str, &[(&str, &str)])],
) {
    for (idx, (heading, rows)) in sections.iter().enumerate() {
        if idx > 0 {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
        }
        section_heading(ui, heading);
        ui.add_space(4.0);
        egui::Grid::new((id_prefix, idx))
            .num_columns(2)
            .spacing([16.0, 5.0])
            .show(ui, |ui| {
                for (k, v) in *rows {
                    egui::Frame::new()
                        .fill(pal.control)
                        .stroke(Stroke::new(1.0, pal.border))
                        .corner_radius(CornerRadius::same(3))
                        .inner_margin(egui::Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.label(semibold_text(*k, 11.5).color(pal.text_primary));
                        });
                    ui.label(RichText::new(*v).size(12.5).color(pal.text_secondary));
                    ui.end_row();
                }
            });
    }
}
