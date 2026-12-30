use crate::import_channels_ui::show_channels_section;
use crate::import_state::{
    DestinationMode, FinishedImport, ImportUiAction, ImportWizardState, phase_label,
};
use crate::theme::{UiPalette, section_heading, semibold_text};
use crate::tooltips::{
    tip_button, tip_button_enabled, tip_button_enabled_min_size, tip_checkbox, tip_combo_box,
    tip_drag_value, tip_text_edit_multiline, tip_text_edit_singleline,
};
use crate::widgets::{labeled_row, segmented_button, selectable_value_item};
use egui::{CornerRadius, Rect, RichText, Stroke};
use m4d_format::{GlassReference, IntensityType, PhysicalUnit, ReferenceAxis};
use std::sync::atomic::Ordering;

pub fn show_import_wizard(
    ui: &mut egui::Ui,
    state: &mut ImportWizardState,
    dest_open_in_tab: bool,
) -> (Option<ImportUiAction>, Vec<(usize, Rect)>) {
    let mut action = None;
    let mut channel_drop_rects: Vec<(usize, Rect)> = Vec::new();
    let pal = UiPalette::from_visuals(ui.visuals());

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
                            if tip_button_enabled(
                                ui,
                                state.running.is_none() && state.pending_warnings.is_none(),
                                "Back",
                                "Return to start screen",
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
                            let (accept_lbl, accept_tip) = if state
                                .pending_warnings
                                .as_ref()
                                .is_some_and(|pw| pw.temp_guard.is_some())
                            {
                                (
                                    "Open Dataset",
                                    "Accept warnings and open the packaged dataset",
                                )
                            } else {
                                (
                                    "Publish Package",
                                    "Accept warnings and publish the .m4d package",
                                )
                            };
                            ui.horizontal(|ui| {
                                if tip_button(ui, accept_lbl, accept_tip).clicked() {
                                    accept = true;
                                }
                                if tip_button(
                                    ui,
                                    "Decline",
                                    "Discard the packaged dataset and adjust import settings",
                                )
                                .clicked()
                                {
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
                            if tip_button(ui, "Cancel", "Cancel dataset packaging").clicked() {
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
                                        if tip_button(
                                            ui,
                                            "Open dataset",
                                            "Open the newly packaged dataset in the viewer",
                                        )
                                        .clicked()
                                        {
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
                    if state.sync_glass_auto_invalidation() {
                        ui.ctx().request_repaint();
                    }

                    ui.add_space(4.0);
                    show_review_card(ui, state, &pal, max_t, dest_open_in_tab);
                });
            });
        });

    (action, channel_drop_rects)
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
                "Package into a temporary directory deleted on close",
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
                "Save the packaged .m4d dataset to a chosen folder",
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
                tip_text_edit_singleline(
                    ui,
                    &mut state.package_file_name,
                    |te| te.hint_text(&pkg_placeholder).desired_width(240.0),
                    "Output .m4d package directory name",
                );
                if tip_button(
                    ui,
                    "Choose destination directory",
                    "Browse for the parent directory for the .m4d package",
                )
                .clicked()
                {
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
                    if tip_checkbox(
                        ui,
                        &mut confirmed,
                        format!("Confirm destructive overwrite of {}", p.display()),
                        "Confirm replacing the existing .m4d package at this path",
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
            tip_text_edit_singleline(
                ui,
                &mut state.dataset_name,
                |te| te.hint_text(&name_placeholder).desired_width(460.0),
                "Display name stored in the dataset manifest",
            );
        });
        labeled_row(ui, "Description", |ui| {
            tip_text_edit_multiline(
                ui,
                &mut state.dataset_description,
                |te| te.desired_rows(3).desired_width(460.0),
                "Optional dataset notes stored in the manifest",
            );
        });
        labeled_row(ui, "Quantization", |ui| {
            ui.horizontal(|ui| {
                if segmented_button(
                    ui,
                    "8-bit",
                    state.target_intensity == IntensityType::U8,
                    76.0,
                    "Quantize intensity bricks to 8-bit unsigned integers",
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
                    "Quantize intensity bricks to 16-bit unsigned integers",
                )
                .clicked()
                {
                    state.target_intensity = IntensityType::U16;
                }
            });
        });
        labeled_row(ui, "Voxel spacing", |ui| {
            ui.horizontal(|ui| {
                tip_checkbox(
                    ui,
                    &mut state.spacing_known,
                    "Known",
                    "Specify physical voxel spacing along X, Y, and Z",
                );
                let prev_unit = state.spacing_unit;
                tip_combo_box(
                    ui,
                    "spacing-unit",
                    state.spacing_unit.symbol(),
                    None,
                    "Physical unit for voxel spacing entry",
                    |ui| {
                        for u in [
                            PhysicalUnit::Angstrom,
                            PhysicalUnit::Nanometer,
                            PhysicalUnit::Micrometer,
                            PhysicalUnit::Millimeter,
                        ] {
                            selectable_value_item(
                                ui,
                                &mut state.spacing_unit,
                                u,
                                u.symbol(),
                                "Select voxel spacing physical unit",
                            );
                        }
                    },
                );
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
                    tip_drag_value(
                        ui,
                        &mut state.spacing_xyz[0],
                        |dv| dv.range(1e-6..=1e6).speed(0.01),
                        "Physical voxel spacing along X",
                    );
                    ui.label("Y");
                    tip_drag_value(
                        ui,
                        &mut state.spacing_xyz[1],
                        |dv| dv.range(1e-6..=1e6).speed(0.01),
                        "Physical voxel spacing along Y",
                    );
                    ui.label("Z");
                    tip_drag_value(
                        ui,
                        &mut state.spacing_xyz[2],
                        |dv| dv.range(1e-6..=1e6).speed(0.01),
                        "Physical voxel spacing along Z",
                    );
                });
            });
        }
        state.sync_glass_auto_invalidation();
        show_glass_reference_rows(ui, state, pal);
    });
}

fn show_glass_reference_rows(ui: &mut egui::Ui, state: &mut ImportWizardState, pal: &UiPalette) {
    let detecting = state.is_detecting_glass();
    let can_detect = state.can_auto_detect_glass();
    let detect_lbl = if detecting {
        "Detecting..."
    } else {
        "Auto-detect"
    };
    let detect_tip = if detecting {
        "Detecting coverslip tilt angle from the first channel background mask"
    } else if can_detect {
        "Detect coverslip tilt angle from the first channel background mask and voxel spacing"
    } else {
        "Load a channel with an active background mask to auto-detect the glass reference"
    };
    let mut is_set = state.glass_reference.is_some();
    let mut toggle_changed = false;
    let mut trigger_detect = false;

    labeled_row(ui, "Glass reference", |ui| {
        if tip_button_enabled(ui, can_detect, detect_lbl, detect_tip).clicked() {
            trigger_detect = true;
        }
        if tip_checkbox(
            ui,
            &mut is_set,
            "Set",
            "Specify a tilted glass coverslip reference frame for this dataset",
        )
        .changed()
        {
            toggle_changed = true;
        }
    });

    if trigger_detect {
        state.start_glass_detect();
    } else if toggle_changed {
        let next = is_set.then_some(GlassReference {
            axis: ReferenceAxis::Y,
            angle_deg: 0.0,
            flip_z: false,
        });
        state.set_manual_glass_reference(next);
    }

    if let Some(mut gr) = state.glass_reference {
        let mut edited = false;
        labeled_row(ui, "", |ui| {
            if tip_checkbox(
                ui,
                &mut gr.flip_z,
                "Flip Z",
                "Invert axis perpendicular to the coverslip",
            )
            .changed()
            {
                edited = true;
            }
            if tip_drag_value(
                ui,
                &mut gr.angle_deg,
                |dv| {
                    dv.range(-90.0..=90.0)
                        .speed(0.1)
                        .max_decimals(2)
                        .suffix("°")
                },
                "Coverslip tilt angle in degrees (-90° to 90°)",
            )
            .changed()
            {
                edited = true;
            }
            for (axis, tip) in [
                (ReferenceAxis::Z, "Rotate in XY plane around Z"),
                (ReferenceAxis::Y, "Tilt in XZ plane around Y"),
                (ReferenceAxis::X, "Tilt in YZ plane around X"),
            ] {
                if segmented_button(ui, axis.label(), gr.axis == axis, 28.0, tip).clicked()
                    && gr.axis != axis
                {
                    gr.axis = axis;
                    edited = true;
                }
            }
        });
        if edited {
            state.set_manual_glass_reference(Some(gr));
        }
    }

    if let Some(ref msg) = state.glass_detect_error {
        labeled_row(ui, "", |ui| {
            ui.colored_label(pal.warn, msg);
        });
    }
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
    let can_run = first_dims.is_some() && dest_ready && !state.is_detecting_glass();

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
        let (btn_lbl, btn_tip) = if exists {
            (
                "Overwrite and process dataset",
                "Overwrite the existing package and build the .m4d dataset",
            )
        } else {
            ("Process dataset", "Package source stacks into .m4d format")
        };
        if tip_button_enabled_min_size(
            ui,
            can_run,
            semibold_text(btn_lbl, 13.0),
            egui::vec2(180.0, 32.0),
            btn_tip,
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
