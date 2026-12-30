use crate::drop_zone::paths_drop_zone;
use crate::icons::{Icon, icon_button};
use crate::import_state::{ImportUiAction, ImportWizardState, parse_seed_list};
use crate::import_ui::card_frame;
use crate::theme::{UiPalette, section_heading, semibold_text};
use crate::tooltips::{
    tip_button, tip_checkbox, tip_checkbox_enabled, tip_collapsing_header_id, tip_small_button,
    tip_text_edit_singleline,
};
use crate::widgets::{segmented_button, show_slider_u32};
use egui::{Rect, RichText};
use m4d_packaging::{ChannelSourceKind, SourceDataset, resolve_background_seeds};

pub(crate) fn show_channels_section(
    ui: &mut egui::Ui,
    state: &mut ImportWizardState,
    pal: &UiPalette,
    max_t: u32,
    action: &mut Option<ImportUiAction>,
    channel_drop_rects: &mut Vec<(usize, Rect)>,
) {
    let shared_owner = state.shared_bg_owner();

    ui.horizontal(|ui| {
        section_heading(ui, &format!("Channels ({})", state.channels.len()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if tip_button(ui, "Add new channel", "Add another input channel source").clicked() {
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
        .position(|c| c.source_paths.is_empty())
        .unwrap_or(ch_len.saturating_sub(1));

    let mut intensity_offset = 0usize;
    let mut seg_offset = 0usize;
    for (idx, row) in state.channels.iter_mut().enumerate() {
        let row_sub_count = row
            .inspection
            .as_ref()
            .map_or(1, |i| i.channels.len().max(1));
        let label_placeholder = match row.kind {
            ChannelSourceKind::Intensity => {
                let ph = match row.inspection.as_ref() {
                    Some(insp)
                        if insp.channels.len() == 1 && insp.channels[0].has_explicit_label =>
                    {
                        insp.channels[0].label.clone()
                    }
                    Some(insp)
                        if insp.channels.len() > 1
                            && insp.channels.iter().all(|c| c.has_explicit_label) =>
                    {
                        insp.channels
                            .iter()
                            .map(|c| c.label.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                    _ if row_sub_count > 1 => format!(
                        "Channel {}\u{2013}{}",
                        intensity_offset + 1,
                        intensity_offset + row_sub_count
                    ),
                    _ => format!("Channel {}", intensity_offset + 1),
                };
                intensity_offset += row_sub_count;
                ph
            }
            ChannelSourceKind::Segmentation => {
                let ph = match row.inspection.as_ref() {
                    Some(insp)
                        if insp.channels.len() == 1 && insp.channels[0].has_explicit_label =>
                    {
                        insp.channels[0].label.clone()
                    }
                    Some(insp)
                        if insp.channels.len() > 1
                            && insp.channels.iter().all(|c| c.has_explicit_label) =>
                    {
                        insp.channels
                            .iter()
                            .map(|c| c.label.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                    _ if row_sub_count > 1 => format!(
                        "Segmentation {}\u{2013}{}",
                        seg_offset + 1,
                        seg_offset + row_sub_count
                    ),
                    _ => format!("Segmentation {}", seg_offset + 1),
                };
                seg_offset += row_sub_count;
                ph
            }
        };
        card_frame(pal).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    semibold_text(format!("Channel {}", idx + 1), 13.0).color(pal.text_primary),
                );
                tip_text_edit_singleline(
                    ui,
                    &mut row.label,
                    |te| te.hint_text(&label_placeholder).desired_width(160.0),
                    "Channel display name",
                );
                if segmented_button(
                    ui,
                    "Intensity",
                    row.kind == ChannelSourceKind::Intensity,
                    80.0,
                    "Import source as an intensity image channel",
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
                    "Import source as a discrete segmentation label channel",
                )
                .clicked()
                {
                    kind_req = Some((idx, ChannelSourceKind::Segmentation));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ch_len > 1
                        && icon_button(ui, Icon::Trash, 22.0, false, true, "Remove channel")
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
                    if icon_button(ui, Icon::ArrowUp, 22.0, false, idx > 0, "Move up").clicked() {
                        move_req = Some((idx, -1));
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if tip_small_button(ui, "Folder...", "Select a folder of source image files")
                        .clicked()
                    {
                        *action = Some(ImportUiAction::PickChannelFolder(row.id));
                    }
                    if tip_small_button(ui, "Files...", "Select one or more source image files")
                        .clicked()
                    {
                        *action = Some(ImportUiAction::PickChannelFiles(row.id));
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let drop = paths_drop_zone(
                            ui,
                            ("ch-source-drop", row.id),
                            pal,
                            &row.source_paths,
                            "Drop files or a folder here, or click to browse",
                            idx == fallback_drop_idx,
                            !ui.is_enabled(),
                        );
                        channel_drop_rects.push((idx, drop.rect));
                        if drop.browse_clicked {
                            *action = Some(ImportUiAction::PickChannelFiles(row.id));
                        } else if drop.clear_clicked {
                            clear_req = Some(idx);
                        }
                    });
                });
            });

            if let Some(ref err) = row.inspect_error {
                ui.colored_label(pal.error, err);
            } else if let Some(ref insp) = row.inspection {
                let summary = if insp.file_count > 1 {
                    format!(
                        "{}×{}×{}  ·  T={}  ·  C={}  ·  {} files",
                        insp.dimensions_xyz[0],
                        insp.dimensions_xyz[1],
                        insp.dimensions_xyz[2],
                        insp.timepoint_count,
                        insp.channels.len(),
                        insp.file_count
                    )
                } else {
                    format!(
                        "{}×{}×{}  ·  T={}  ·  C={}",
                        insp.dimensions_xyz[0],
                        insp.dimensions_xyz[1],
                        insp.dimensions_xyz[2],
                        insp.timepoint_count,
                        insp.channels.len()
                    )
                };
                ui.label(
                    RichText::new(summary)
                        .monospace()
                        .size(11.5)
                        .color(pal.text_secondary),
                );
                if row.kind == ChannelSourceKind::Segmentation
                    && insp.timepoint_count == 1
                    && max_t > 1
                {
                    tip_checkbox(
                        ui,
                        &mut row.repeat_across_time,
                        "Repeat across time",
                        "Reuse this single-timepoint segmentation across all timepoints",
                    );
                }
            }

            let show_bg = row.kind == ChannelSourceKind::Intensity
                && shared_owner.is_none_or(|owner| owner == idx);
            if show_bg {
                let has_detected = !row.detected_padding.is_empty();
                tip_collapsing_header_id(
                    ui,
                    ("bg-mask", row.id, &row.source_paths),
                    "Background mask",
                    has_detected,
                    "Configure background padding values to mask out during packaging",
                    |ui| {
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
                                        format!("{} ({pct_str})", format_padding_value(cand.value))
                                    };
                                    tip_checkbox(
                                        ui,
                                        checked,
                                        label,
                                        "Mask out voxels with this detected padding value",
                                    );
                                }
                            });
                        }
                        ui.horizontal(|ui| {
                            ui.label("Custom values");
                            tip_text_edit_singleline(
                                ui,
                                &mut row.bg_values_text,
                                |te| te,
                                "Comma-separated background values to mask out",
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Seeds (x,y,z; ...)");
                            let changed = tip_text_edit_singleline(
                                ui,
                                &mut row.bg_seeds_text,
                                |te| te,
                                "Voxel coordinates (x,y,z; ...) to sample background values",
                            )
                            .changed();
                            if (changed
                                || tip_small_button(
                                    ui,
                                    "Resolve",
                                    "Sample intensity values at the specified seed voxels",
                                )
                                .clicked())
                                && !row.source_paths.is_empty()
                            {
                                let seeds = parse_seed_list(&row.bg_seeds_text);
                                if seeds.is_empty() {
                                    row.resolved_seeds.clear();
                                    row.seed_error = None;
                                } else if let Ok((ds, _)) =
                                    SourceDataset::open_paths(&row.source_paths)
                                {
                                    match resolve_background_seeds(&ds, 0, 0, &seeds) {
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
                            show_slider_u32(
                                ui,
                                &mut row.bg_dilation,
                                0..=8,
                                110.0,
                                "Mask dilation",
                                "Dilate the background mask by this many voxels",
                            );
                            ui.label(
                                RichText::new(format!("{}", row.bg_dilation))
                                    .monospace()
                                    .size(11.5)
                                    .color(pal.text_primary),
                            );
                            tip_checkbox_enabled(
                                ui,
                                !row.source_paths.is_empty(),
                                &mut row.bg_share,
                                "Use this mask for all other intensity channels",
                                "Apply this channel's background mask to every intensity channel",
                            );
                        });
                    },
                );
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
