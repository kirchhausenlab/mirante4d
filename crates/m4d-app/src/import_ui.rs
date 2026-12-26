use crate::config::{AppConfig, ThemeMode};
use crate::icons::{Icon, icon_button};
use crate::import_channels_ui::show_channels_section;
use crate::import_state::{
    DestinationMode, FinishedImport, ImportUiAction, ImportWizardState, phase_label,
};
use crate::resource_ui::{
    ResourceViewData, show_resource_popover_button, show_resource_usage_block,
};
use crate::theme::{UiPalette, section_heading, semibold_text};
use crate::widgets::{labeled_row, segmented_button, show_memory_controls};
use egui::{CornerRadius, Rect, RichText, Stroke};
use m4d_format::{IntensityType, PhysicalUnit};
use std::sync::atomic::Ordering;

pub fn show_import_wizard(
    ui: &mut egui::Ui,
    state: &mut ImportWizardState,
    config: &mut AppConfig,
    settings_open: &mut bool,
    resources: &ResourceViewData,
    dest_open_in_tab: bool,
) -> (Option<ImportUiAction>, bool, Vec<(usize, Rect)>) {
    let mut action = None;
    let mut resource_open = false;
    let mut channel_drop_rects: Vec<(usize, Rect)> = Vec::new();
    let pal = UiPalette::from_visuals(ui.visuals());

    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (theme_icon, theme_tip) = match config.theme {
                ThemeMode::Dark => (Icon::Sun, "Switch to light theme"),
                ThemeMode::Light => (Icon::Moon, "Switch to dark theme"),
            };
            if icon_button(ui, theme_icon, 28.0, false, true, theme_tip).clicked() {
                action = Some(ImportUiAction::ToggleTheme);
            }
            if icon_button(
                ui,
                Icon::Settings,
                28.0,
                *settings_open,
                true,
                "Memory settings",
            )
            .clicked()
            {
                *settings_open = !*settings_open;
            }
            resource_open = show_resource_popover_button(ui, "import-resources", resources, 28.0);
        });
    });

    if *settings_open {
        resource_open = true;
        let max_w = ui.available_width().min(420.0);
        ui.horizontal(|ui| {
            let pad = (ui.available_width() - max_w).max(0.0);
            if pad > 0.0 {
                ui.add_space(pad);
            }
            card_frame(&pal).show(ui, |ui| {
                ui.set_width((max_w - 26.0).max(200.0));
                section_heading(ui, "Memory");
                ui.add_space(4.0);
                if show_memory_controls(
                    ui,
                    &mut config.budgets,
                    &mut config.auto_memory,
                    resources.detected_vram,
                ) {
                    config.save();
                }
                ui.add_space(6.0);
                show_resource_usage_block(ui, resources);
            });
        });
        ui.add_space(8.0);
    }

    let stage_w = ui.available_width().min(760.0);
    let side_pad = ((ui.available_width() - stage_w) * 0.5).max(0.0);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                if side_pad > 0.0 {
                    ui.add_space(side_pad);
                }
                ui.vertical(|ui| {
                    ui.set_width(stage_w);

                    ui.horizontal(|ui| {
                        ui.label(
                            semibold_text("Set up a new dataset", 18.0).color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    state.running.is_none() && state.pending_warnings.is_none(),
                                    egui::Button::new("Back"),
                                )
                                .clicked()
                            {
                                action = Some(ImportUiAction::Close);
                            }
                        });
                    });
                    ui.add_space(8.0);

                    if state.pending_warnings.is_some() {
                        let mut accept = false;
                        let mut decline = false;
                        card_frame(&pal).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            section_heading(ui, "Review packaging warnings");
                            ui.add_space(6.0);
                            if let Some(ref pw) = state.pending_warnings {
                                for w in &pw.warnings {
                                    ui.colored_label(pal.warn, format!("• {w}"));
                                }
                            }
                            ui.add_space(10.0);
                            let accept_lbl = if state
                                .pending_warnings
                                .as_ref()
                                .is_some_and(|pw| pw.temp_guard.is_some())
                            {
                                "Open Dataset"
                            } else {
                                "Publish Package"
                            };
                            ui.horizontal(|ui| {
                                if ui.button(accept_lbl).clicked() {
                                    accept = true;
                                }
                                if ui.button("Decline").clicked() {
                                    decline = true;
                                }
                            });
                        });
                        if accept && let Some(pw) = state.pending_warnings.take() {
                            action = Some(ImportUiAction::OpenPackaged(FinishedImport {
                                path: pw.path,
                                temp_guard: pw.temp_guard,
                                suggested_save_dir: pw.suggested_save_dir,
                                auto_open: false,
                            }));
                        } else if decline {
                            state.decline_pending_warnings();
                        }
                        return;
                    }

                    if let Some(run) = &state.running {
                        card_frame(&pal).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if let Some(p) = &run.last_progress {
                                ui.label(
                                    semibold_text(
                                        format!("{}: {}", phase_label(p.phase), p.detail),
                                        13.5,
                                    )
                                    .color(pal.text_primary),
                                );
                                ui.add_space(6.0);
                                ui.add(egui::ProgressBar::new(p.fraction).show_percentage());
                                let eta = p
                                    .eta_secs
                                    .map(|s| format!("ETA {:.0}s", s))
                                    .unwrap_or_else(|| "ETA --".to_string());
                                ui.label(
                                    RichText::new(format!(
                                        "{} / {}  ·  {:.1}s  ·  {eta}",
                                        p.completed, p.total, p.elapsed_secs
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(pal.text_secondary),
                                );
                            } else {
                                ui.label("Starting...");
                            }
                            ui.add_space(10.0);
                            if ui.button("Cancel").clicked() {
                                run.cancel.store(true, Ordering::Relaxed);
                            }
                        });
                        return;
                    }

                    if state.finished.is_some() {
                        let mut open_clicked = false;
                        card_frame(&pal).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if let Some(ref fin) = state.finished {
                                    ui.colored_label(
                                        pal.success,
                                        format!("Packaged: {}", fin.path.display()),
                                    );
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button("Open dataset").clicked() {
                                            open_clicked = true;
                                        }
                                    },
                                );
                            });
                        });
                        if open_clicked && let Some(fin) = state.finished.take() {
                            action = Some(ImportUiAction::OpenPackaged(fin));
                        }
                        ui.add_space(8.0);
                    }
                    if let Some(ref err) = state.error {
                        ui.colored_label(pal.error, err);
                        ui.add_space(6.0);
                    }

                    show_destination_card(ui, state, &pal, dest_open_in_tab, &mut action);
                    ui.add_space(10.0);

                    show_dataset_card(ui, state, &pal);
                    ui.add_space(10.0);

                    let max_t = state
                        .channels
                        .iter()
                        .filter_map(|c| c.inspection.as_ref().map(|i| i.timepoint_count))
                        .max()
                        .unwrap_or(1);
                    show_channels_section(
                        ui,
                        state,
                        &pal,
                        max_t,
                        &mut action,
                        &mut channel_drop_rects,
                    );

                    ui.add_space(4.0);
                    show_review_card(ui, state, &pal, max_t, dest_open_in_tab);
                });
            });
        });

    (action, resource_open, channel_drop_rects)
}

fn show_destination_card(
    ui: &mut egui::Ui,
    state: &mut ImportWizardState,
    pal: &UiPalette,
    dest_open_in_tab: bool,
    action: &mut Option<ImportUiAction>,
) {
    card_frame(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        section_heading(ui, "Destination");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if segmented_button(
                ui,
                "Temporary",
                state.destination_mode == DestinationMode::Temporary,
                110.0,
            )
            .clicked()
            {
                state.set_destination_mode(DestinationMode::Temporary);
            }
            if segmented_button(
                ui,
                "Save to folder",
                state.destination_mode == DestinationMode::Saved,
                110.0,
            )
            .clicked()
            {
                state.set_destination_mode(DestinationMode::Saved);
            }
        });

        if state.destination_mode == DestinationMode::Saved {
            ui.add_space(6.0);
            let pkg_placeholder = state.placeholder_package_file_name();
            ui.horizontal(|ui| {
                ui.label("Package name");
                ui.add(
                    egui::TextEdit::singleline(&mut state.package_file_name)
                        .hint_text(&pkg_placeholder)
                        .desired_width(240.0),
                );
                if ui.button("Choose destination directory").clicked() {
                    *action = Some(ImportUiAction::PickDestinationDir);
                }
            });
            if let Err(ref name_err) = state.validated_saved_package_name() {
                ui.colored_label(pal.error, name_err);
            } else if let Some(ref p) = state.resolved_destination() {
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
                } else if std::fs::symlink_metadata(p).is_ok() {
                    let mut confirmed = state.is_overwrite_confirmed(p);
                    if ui
                        .checkbox(
                            &mut confirmed,
                            format!("Confirm destructive overwrite of {}", p.display()),
                        )
                        .changed()
                    {
                        state.set_overwrite_confirmed(p, confirmed);
                    }
                }
            }
        }
    });
}

fn show_dataset_card(ui: &mut egui::Ui, state: &mut ImportWizardState, pal: &UiPalette) {
    let name_placeholder = state.placeholder_dataset_name();
    card_frame(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        section_heading(ui, "Dataset");
        ui.add_space(4.0);
        labeled_row(ui, "Name", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut state.dataset_name)
                    .hint_text(&name_placeholder)
                    .desired_width(460.0),
            );
        });
        labeled_row(ui, "Description", |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut state.dataset_description)
                    .desired_rows(3)
                    .desired_width(460.0),
            );
        });
        labeled_row(ui, "Quantization", |ui| {
            ui.horizontal(|ui| {
                if segmented_button(
                    ui,
                    "8-bit",
                    state.target_intensity == IntensityType::U8,
                    76.0,
                )
                .clicked()
                {
                    state.target_intensity = IntensityType::U8;
                }
                if segmented_button(
                    ui,
                    "16-bit",
                    state.target_intensity == IntensityType::U16,
                    76.0,
                )
                .clicked()
                {
                    state.target_intensity = IntensityType::U16;
                }
            });
        });
        labeled_row(ui, "Voxel spacing", |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut state.spacing_known, "Known");
                let prev_unit = state.spacing_unit;
                egui::ComboBox::from_id_salt("spacing-unit")
                    .selected_text(state.spacing_unit.symbol())
                    .show_ui(ui, |ui| {
                        for u in [
                            PhysicalUnit::Angstrom,
                            PhysicalUnit::Nanometer,
                            PhysicalUnit::Micrometer,
                            PhysicalUnit::Millimeter,
                        ] {
                            ui.selectable_value(&mut state.spacing_unit, u, u.symbol());
                        }
                    });
                if state.spacing_unit != prev_unit {
                    let ratio = prev_unit.micrometers_per_unit()
                        / state.spacing_unit.micrometers_per_unit();
                    for v in &mut state.spacing_xyz {
                        *v *= ratio;
                    }
                }
            });
        });
        if state.spacing_known {
            labeled_row(ui, "", |ui| {
                ui.horizontal(|ui| {
                    ui.label("X");
                    ui.add(
                        egui::DragValue::new(&mut state.spacing_xyz[0])
                            .range(1e-6..=1e6)
                            .speed(0.01),
                    );
                    ui.label("Y");
                    ui.add(
                        egui::DragValue::new(&mut state.spacing_xyz[1])
                            .range(1e-6..=1e6)
                            .speed(0.01),
                    );
                    ui.label("Z");
                    ui.add(
                        egui::DragValue::new(&mut state.spacing_xyz[2])
                            .range(1e-6..=1e6)
                            .speed(0.01),
                    );
                });
            });
        }
    });
}

fn show_review_card(
    ui: &mut egui::Ui,
    state: &mut ImportWizardState,
    pal: &UiPalette,
    max_t: u32,
    dest_open_in_tab: bool,
) {
    let first_dims = state
        .channels
        .iter()
        .find_map(|c| c.inspection.as_ref().map(|i| i.dimensions_xyz));
    let inspected_count = state
        .channels
        .iter()
        .filter(|c| c.inspection.is_some())
        .count();
    let (exists, dest_ready) = match state.destination_mode {
        DestinationMode::Temporary => (false, true),
        DestinationMode::Saved => {
            let resolved = state.resolved_destination();
            let ex = resolved
                .as_ref()
                .is_some_and(|p| std::fs::symlink_metadata(p).is_ok());
            let confirmed = resolved
                .as_ref()
                .is_some_and(|p| state.is_overwrite_confirmed(p));
            (
                ex,
                resolved.is_some() && !dest_open_in_tab && (!ex || confirmed),
            )
        }
    };
    let can_run = first_dims.is_some() && dest_ready;

    card_frame(pal).show(ui, |ui| {
        ui.set_width(ui.available_width());
        section_heading(ui, "Dataset review");
        if let Some(dims) = first_dims {
            ui.label(format!(
                "Channels: {}  ·  Dimensions: {}×{}×{}  ·  Timepoints: {}",
                inspected_count, dims[0], dims[1], dims[2], max_t
            ));
        }
        ui.add_space(6.0);
        let btn_lbl = if exists {
            "Overwrite and process dataset"
        } else {
            "Process dataset"
        };
        if ui
            .add_enabled(
                can_run,
                egui::Button::new(semibold_text(btn_lbl, 13.0)).min_size(egui::vec2(180.0, 32.0)),
            )
            .clicked()
        {
            state.start();
        }
    });
}

pub(crate) fn card_frame(pal: &UiPalette) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.surface)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::same(12))
}
