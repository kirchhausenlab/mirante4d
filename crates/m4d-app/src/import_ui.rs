use crate::config::{AppConfig, ThemeMode};
use crate::drop_zone::path_drop_zone;
use crate::icons::{Icon, icon_button};
use crate::import_state::{ImportUiAction, ImportWizardState, parse_seed_list, phase_label};
use crate::resource_ui::{
    ResourceViewData, show_resource_popover_button, show_resource_usage_block,
};
use crate::theme::{UiPalette, section_heading, semibold_text};
use crate::widgets::{labeled_row, segmented_button, show_memory_controls};
use egui::{CornerRadius, Rect, RichText, Stroke};
use m4d_format::{IntensityType, PhysicalUnit};
use m4d_packaging::{ChannelSourceKind, SourceDataset, resolve_background_seeds};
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

                    if let Some(pw) = state.pending_warnings.clone() {
                        card_frame(&pal).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            section_heading(ui, "Review packaging warnings");
                            ui.add_space(6.0);
                            for w in &pw.warnings {
                                ui.colored_label(pal.warn, format!("• {w}"));
                            }
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if ui.button("Publish Package").clicked() {
                                    state.pending_warnings = None;
                                    state.finished_path = Some(pw.path.clone());
                                    action = Some(ImportUiAction::OpenPackaged(pw.path.clone()));
                                }
                                if ui.button("Decline").clicked() {
                                    state.decline_pending_warnings();
                                }
                            });
                        });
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

                    if let Some(ref finished) = state.finished_path {
                        card_frame(&pal).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.colored_label(
                                    pal.success,
                                    format!("Packaged: {}", finished.display()),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.button("Open dataset").clicked() {
                                            action = Some(ImportUiAction::OpenPackaged(
                                                finished.clone(),
                                            ));
                                        }
                                    },
                                );
                            });
                        });
                        ui.add_space(8.0);
                    }
                    if let Some(ref err) = state.error {
                        ui.colored_label(pal.error, err);
                        ui.add_space(6.0);
                    }

                    card_frame(&pal).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_heading(ui, "Dataset");
                        ui.add_space(4.0);
                        labeled_row(ui, "Name", |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut state.dataset_name)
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
                    });

                    ui.add_space(10.0);
                    let shared_owner = state.shared_bg_owner();
                    let max_t = state
                        .channels
                        .iter()
                        .filter_map(|c| c.inspection.as_ref().map(|i| i.timepoint_count))
                        .max()
                        .unwrap_or(1);

                    ui.horizontal(|ui| {
                        section_heading(ui, &format!("Channels ({} / 8)", state.channels.len()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if state.channels.len() < 8 && ui.button("Add new channel").clicked() {
                                state.add_channel();
                            }
                        });
                    });
                    ui.add_space(4.0);

                    let mut move_req: Option<(usize, i32)> = None;
                    let mut remove_req: Option<usize> = None;
                    let mut clear_req: Option<usize> = None;
                    let mut kind_req: Option<(usize, ChannelSourceKind)> = None;
                    let ch_len = state.channels.len();
                    let fallback_drop_idx = state
                        .channels
                        .iter()
                        .position(|c| c.source_path.is_none())
                        .unwrap_or(ch_len.saturating_sub(1));

                    for (idx, row) in state.channels.iter_mut().enumerate() {
                        card_frame(&pal).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    semibold_text(format!("Channel {}", idx + 1), 13.0)
                                        .color(pal.text_primary),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut row.label).desired_width(160.0),
                                );
                                if segmented_button(
                                    ui,
                                    "Intensity",
                                    row.kind == ChannelSourceKind::Intensity,
                                    80.0,
                                )
                                .clicked()
                                {
                                    kind_req = Some((idx, ChannelSourceKind::Intensity));
                                }
                                if segmented_button(
                                    ui,
                                    "Segmentation",
                                    row.kind == ChannelSourceKind::Segmentation,
                                    96.0,
                                )
                                .clicked()
                                {
                                    kind_req = Some((idx, ChannelSourceKind::Segmentation));
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ch_len > 1
                                            && icon_button(
                                                ui,
                                                Icon::Trash,
                                                22.0,
                                                false,
                                                true,
                                                "Remove channel",
                                            )
                                            .clicked()
                                        {
                                            remove_req = Some(idx);
                                        }
                                        if icon_button(
                                            ui,
                                            Icon::ArrowDown,
                                            22.0,
                                            false,
                                            idx + 1 < ch_len,
                                            "Move down",
                                        )
                                        .clicked()
                                        {
                                            move_req = Some((idx, 1));
                                        }
                                        if icon_button(
                                            ui,
                                            Icon::ArrowUp,
                                            22.0,
                                            false,
                                            idx > 0,
                                            "Move up",
                                        )
                                        .clicked()
                                        {
                                            move_req = Some((idx, -1));
                                        }
                                    },
                                );
                            });

                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Folder...").clicked() {
                                            action =
                                                Some(ImportUiAction::PickChannelFolder(row.id));
                                        }
                                        if ui.small_button("File...").clicked() {
                                            action = Some(ImportUiAction::PickChannelFile(row.id));
                                        }
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                let drop = path_drop_zone(
                                                    ui,
                                                    ("ch-source-drop", row.id),
                                                    &pal,
                                                    row.source_path.as_deref(),
                                                    "Drop a file or folder here, or click to browse",
                                                    idx == fallback_drop_idx,
                                                    !ui.is_enabled(),
                                                );
                                                channel_drop_rects.push((idx, drop.rect));
                                                if drop.browse_clicked {
                                                    action =
                                                        Some(ImportUiAction::PickChannelFile(row.id));
                                                } else if drop.clear_clicked {
                                                    clear_req = Some(idx);
                                                }
                                            },
                                        );
                                    },
                                );
                            });

                            if let Some(ref err) = row.inspect_error {
                                ui.colored_label(pal.error, err);
                            } else if let Some(ref insp) = row.inspection {
                                ui.label(
                                    RichText::new(format!(
                                        "{}×{}×{}  ·  T={}  ·  C={}",
                                        insp.dimensions_xyz[0],
                                        insp.dimensions_xyz[1],
                                        insp.dimensions_xyz[2],
                                        insp.timepoint_count,
                                        insp.channels.len()
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(pal.text_secondary),
                                );
                                if row.kind == ChannelSourceKind::Segmentation
                                    && insp.timepoint_count == 1
                                    && max_t > 1
                                {
                                    ui.checkbox(&mut row.repeat_across_time, "Repeat across time");
                                }
                            }

                            let show_bg = row.kind == ChannelSourceKind::Intensity
                                && shared_owner.is_none_or(|owner| owner == idx);
                            if show_bg {
                                let has_detected = !row.detected_padding.is_empty();
                                egui::CollapsingHeader::new("Background mask")
                                    .id_salt(("bg-mask", idx, row.source_path.as_ref()))
                                    .default_open(has_detected)
                                    .show(ui, |ui| {
                                        if has_detected {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label("Detected padding");
                                                for (cand, checked) in &mut row.detected_padding {
                                                    let pct = cand.estimated_fraction * 100.0;
                                                    let pct_str = if pct < 1.0 {
                                                        "<1%".to_string()
                                                    } else {
                                                        format!("~{pct:.0}%")
                                                    };
                                                    let label = if cand.is_nonfinite {
                                                        format!("Non-finite ({pct_str})")
                                                    } else {
                                                        format!(
                                                            "{} ({pct_str})",
                                                            format_padding_value(cand.value)
                                                        )
                                                    };
                                                    ui.checkbox(checked, label);
                                                }
                                            });
                                        }
                                        ui.horizontal(|ui| {
                                            ui.label("Custom values");
                                            ui.text_edit_singleline(&mut row.bg_values_text);
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label("Seeds (x,y,z; ...)");
                                            let changed = ui
                                                .text_edit_singleline(&mut row.bg_seeds_text)
                                                .changed();
                                            if (changed || ui.small_button("Resolve").clicked())
                                                && let Some(ref src) = row.source_path
                                            {
                                                let seeds = parse_seed_list(&row.bg_seeds_text);
                                                if seeds.is_empty() {
                                                    row.resolved_seeds.clear();
                                                    row.seed_error = None;
                                                } else if let Ok((ds, _)) = SourceDataset::open(src)
                                                {
                                                    match resolve_background_seeds(
                                                        &ds, 0, 0, &seeds,
                                                    ) {
                                                        Ok(res) => {
                                                            row.resolved_seeds = res;
                                                            row.seed_error = None;
                                                        }
                                                        Err(e) => {
                                                            row.resolved_seeds.clear();
                                                            row.seed_error = Some(e.to_string());
                                                        }
                                                    }
                                                }
                                            }
                                        });
                                        if let Some(ref se) = row.seed_error {
                                            ui.colored_label(pal.error, se);
                                        } else if !row.resolved_seeds.is_empty() {
                                            let summary: Vec<String> = row
                                                .resolved_seeds
                                                .iter()
                                                .map(|s| {
                                                    format!(
                                                        "({},{},{}) -> {:.2}",
                                                        s.xyz[0], s.xyz[1], s.xyz[2], s.value
                                                    )
                                                })
                                                .collect();
                                            ui.label(
                                                RichText::new(summary.join("  "))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(pal.text_secondary),
                                            );
                                        }
                                        ui.horizontal(|ui| {
                                            ui.label("Mask dilation");
                                            ui.add(egui::Slider::new(&mut row.bg_dilation, 0..=8));
                                            ui.add_enabled(
                                                row.source_path.is_some(),
                                                egui::Checkbox::new(
                                                    &mut row.bg_share,
                                                    "Use this mask for all other intensity channels",
                                                ),
                                            );
                                        });
                                    });
                            }
                        });
                        ui.add_space(6.0);
                    }
                    if let Some(idx) = clear_req {
                        state.clear_channel_source(idx);
                    }
                    if let Some((idx, kind)) = kind_req {
                        state.set_channel_kind(idx, kind);
                    }
                    if let Some((idx, delta)) = move_req {
                        let target = (idx as i32 + delta).clamp(0, ch_len as i32 - 1) as usize;
                        state.channels.swap(idx, target);
                        channel_drop_rects.clear();
                    }
                    if let Some(idx) = remove_req {
                        state.channels.remove(idx);
                        channel_drop_rects.clear();
                    }

                    card_frame(&pal).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_heading(ui, "Voxel spacing");
                        ui.add_space(4.0);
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
                        if state.spacing_known {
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
                        }
                    });

                    ui.add_space(8.0);
                    card_frame(&pal).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        section_heading(ui, "Destination");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("Package name");
                            if ui
                                .text_edit_singleline(&mut state.package_file_name)
                                .changed()
                            {
                                state.confirm_overwrite = false;
                            }
                            if ui.button("Choose destination directory").clicked() {
                                action = Some(ImportUiAction::PickDestinationDir);
                            }
                        });
                        let resolved = state.resolved_destination();
                        if let Some(ref p) = resolved {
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
                            } else if p.exists() {
                                ui.checkbox(
                                    &mut state.confirm_overwrite,
                                    format!("Confirm destructive overwrite of {}", p.display()),
                                );
                            }
                        }
                    });

                    ui.add_space(8.0);
                    let first_dims = state
                        .channels
                        .iter()
                        .find_map(|c| c.inspection.as_ref().map(|i| i.dimensions_xyz));
                    let inspected_count = state
                        .channels
                        .iter()
                        .filter(|c| c.inspection.is_some())
                        .count();
                    let resolved = state.resolved_destination();
                    let exists = resolved.as_ref().is_some_and(|p| p.exists());
                    let can_run = !state.dataset_name.trim().is_empty()
                        && first_dims.is_some()
                        && resolved.is_some()
                        && !dest_open_in_tab
                        && (!exists || state.confirm_overwrite);

                    card_frame(&pal).show(ui, |ui| {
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
                                egui::Button::new(semibold_text(btn_lbl, 13.0))
                                    .min_size(egui::vec2(180.0, 32.0)),
                            )
                            .clicked()
                        {
                            state.start();
                        }
                    });
                });
            });
        });

    (action, resource_open, channel_drop_rects)
}

fn format_padding_value(v: f64) -> String {
    if v == 0.0 {
        return "0".to_string();
    }
    if v.fract() == 0.0 && v.abs() < 1e12 {
        return format!("{}", v as i64);
    }
    if v.abs() < 1e-3 || v.abs() >= 1e7 {
        return format!("{v:.3e}");
    }
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn card_frame(pal: &UiPalette) -> egui::Frame {
    egui::Frame::new()
        .fill(pal.surface)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::same(12))
}
