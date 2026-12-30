use crate::theme::{UiPalette, UiSurface};
use crate::widgets::{
    labeled_row, labeled_slider_f32, labeled_slider_i32, segmented_button, selectable_item,
    show_dual_range_slider,
};
use egui::RichText;
use m4d_annotations::FillScope;
use m4d_format::PhysicalUnit;
use m4d_viewer::{ActiveTool, SegJobStatus, SegToolKind, ViewerSession};

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_seg_tool_options(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    pal: &UiPalette,
    active_tool: ActiveTool,
    cur_t: u32,
    intensity_labels: &[String],
    min_sp: f64,
    phys_unit: PhysicalUnit,
    active_lbl_editable: bool,
    surface: UiSurface,
) {
    let um_per_unit = phys_unit.micrometers_per_unit();
    let unit_sym = phys_unit.symbol();
    let ann = session.annotations_mut();
    ui.add_space(4.0);
    match active_tool {
        ActiveTool::Seg(SegToolKind::PaintBrush | SegToolKind::EraseBrush) => {
            let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
            if surface == UiSurface::Desktop {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if segmented_button(ui, "2D", !ann.brush_3d, half_w).clicked() {
                        ann.brush_3d = false;
                    }
                    if segmented_button(ui, "3D", ann.brush_3d, half_w).clicked() {
                        ann.brush_3d = true;
                    }
                });
            }
            let was_phys = ann.brush_physical;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if segmented_button(ui, "Voxel", !ann.brush_physical, half_w).clicked() {
                    ann.brush_physical = false;
                }
                if segmented_button(ui, "Physical", ann.brush_physical, half_w).clicked() {
                    ann.brush_physical = true;
                }
            });
            if was_phys != ann.brush_physical {
                if ann.brush_physical {
                    ann.brush_radius = (ann.brush_radius * min_sp).max(min_sp * 0.5);
                } else {
                    ann.brush_radius = (ann.brush_radius / min_sp).clamp(0.5, 100.0);
                }
            }
            let is_phys = ann.brush_physical;
            let mut diameter = if is_phys {
                phys_unit.from_micrometers(ann.brush_radius * 2.0) as f32
            } else {
                (ann.brush_radius * 2.0) as f32
            };
            let (d_min, d_max) = if is_phys {
                (
                    phys_unit.from_micrometers(min_sp) as f32,
                    phys_unit.from_micrometers(min_sp * 200.0) as f32,
                )
            } else {
                (1.0, 200.0)
            };
            if labeled_slider_f32(
                ui,
                "Diameter",
                &mut diameter,
                d_min..=d_max,
                |v| {
                    if is_phys {
                        format!("{v:.2} {unit_sym}")
                    } else {
                        format!("{v:.1} vox")
                    }
                },
                false,
            ) {
                ann.brush_radius = if is_phys {
                    (f64::from(diameter) * um_per_unit * 0.5).max(min_sp * 0.5)
                } else {
                    (f64::from(diameter) * 0.5).max(0.5)
                };
            }
            if active_tool == ActiveTool::Seg(SegToolKind::PaintBrush) {
                ui.checkbox(&mut ann.brush_overwrite_others, "Overwrite other labels");
            } else {
                ui.checkbox(&mut ann.erase_any_label, "Erase any label");
            }
        }
        ActiveTool::Seg(SegToolKind::PaintFill) => {
            if !intensity_labels.is_empty() {
                let cur_lbl = match ann.fill_source_channel {
                    None => "Auto (picked)".to_string(),
                    Some(i) => intensity_labels.get(i).cloned().unwrap_or_default(),
                };
                labeled_row(ui, "Source", |ui| {
                    egui::ComboBox::from_id_salt("fill-src-ch")
                        .width(136.0)
                        .selected_text(cur_lbl)
                        .show_ui(ui, |ui| {
                            if selectable_item(
                                ui,
                                ann.fill_source_channel.is_none(),
                                "Auto (picked)",
                            )
                            .clicked()
                            {
                                ann.fill_source_channel = None;
                            }
                            for (idx, name) in intensity_labels.iter().enumerate() {
                                if selectable_item(ui, ann.fill_source_channel == Some(idx), name)
                                    .clicked()
                                {
                                    ann.fill_source_channel = Some(idx);
                                }
                            }
                        });
                });
            }
            let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if segmented_button(ui, "Relative", !ann.fill_absolute_mode, half_w).clicked() {
                    ann.fill_absolute_mode = false;
                }
                if segmented_button(ui, "Absolute", ann.fill_absolute_mode, half_w).clicked() {
                    ann.fill_absolute_mode = true;
                }
            });
            if ann.fill_absolute_mode {
                ann.fill_abs_low_pct = ann.fill_abs_low_pct.clamp(0.0, 100.0);
                ann.fill_abs_high_pct = ann.fill_abs_high_pct.clamp(ann.fill_abs_low_pct, 100.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Min").size(11.5).color(pal.text_secondary));
                    ui.add(
                        egui::DragValue::new(&mut ann.fill_abs_low_pct)
                            .range(0.0..=100.0)
                            .speed(0.5)
                            .suffix("%"),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::DragValue::new(&mut ann.fill_abs_high_pct)
                                .range(0.0..=100.0)
                                .speed(0.5)
                                .suffix("%"),
                        );
                        ui.label(RichText::new("Max").size(11.5).color(pal.text_secondary));
                    });
                });
                let mut f_lo = ann.fill_abs_low_pct;
                let mut f_hi = ann.fill_abs_high_pct;
                if show_dual_range_slider(ui, "seg-fill-abs", &mut f_lo, &mut f_hi, 0.0, 100.0)
                    .is_some()
                {
                    ann.fill_abs_low_pct = f_lo;
                    ann.fill_abs_high_pct = f_hi;
                }
            } else {
                let mut pct = ann.fill_tolerance_pct;
                if labeled_slider_f32(
                    ui,
                    "Threshold",
                    &mut pct,
                    0.5..=100.0,
                    |v| format!("{v:.0}%"),
                    false,
                ) {
                    ann.fill_tolerance_pct = pct;
                }
                ui.checkbox(&mut ann.fill_invert, "Invert");
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut ann.fill_max_radius_enabled, "Max radius");
                if ann.fill_max_radius_enabled {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::DragValue::new(&mut ann.fill_max_radius)
                                .range(1..=512)
                                .suffix(" vox"),
                        );
                    });
                }
            });
            ui.checkbox(&mut ann.fill_overwrite_others, "Overwrite other labels");
            show_fill_scope_row(ui, &mut ann.fill_scope);
        }
        ActiveTool::Seg(SegToolKind::EraseFill) => {
            ui.checkbox(&mut ann.erase_any_label, "Erase any label");
            show_fill_scope_row(ui, &mut ann.fill_scope);
        }
        ActiveTool::Seg(SegToolKind::ExpandShrink) => {
            let mut vox = ann.expand_shrink_voxels;
            if labeled_slider_i32(ui, "Voxels", &mut vox, -20..=20, |v| format!("{v:+}")) {
                ann.expand_shrink_voxels = vox;
            }
            ui.checkbox(
                &mut ann.expand_shrink_overwrite_others,
                "Overwrite other labels",
            );
            let busy = ann.is_seg_job_running();
            if ui
                .add_enabled(
                    !busy && ann.expand_shrink_voxels != 0 && active_lbl_editable,
                    egui::Button::new("Apply").min_size(egui::vec2(ui.available_width(), 24.0)),
                )
                .clicked()
                && ann.start_expand_shrink(cur_t).unwrap_or(false)
            {
                session.mark_all_dirty();
            }
        }
        _ => {}
    }

    if let Some(status) = session.annotations().pending_seg_job_status() {
        let text = match status {
            SegJobStatus::Fill { visited_voxels } => {
                format!("Filling… {visited_voxels} voxels")
            }
            SegJobStatus::Morph {
                label,
                done_chunks,
                total_chunks,
            } if total_chunks > 0 => format!("{label}… {done_chunks}/{total_chunks} chunks"),
            SegJobStatus::Morph { label, .. } => format!("{label}…"),
        };
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(text).size(11.5).color(pal.warn));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Cancel").clicked() {
                    session.annotations_mut().cancel_pending_seg_job();
                }
            });
        });
    } else if let Some(ref summary) = session.annotations().last_op_summary {
        ui.add_space(4.0);
        ui.label(RichText::new(summary).size(11.5).color(pal.text_muted));
    }
}

fn show_fill_scope_row(ui: &mut egui::Ui, scope: &mut FillScope) {
    let w = ((ui.available_width() - 12.0) * 0.25).max(40.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (s, lbl) in [
            (FillScope::Volume3D, "3D"),
            (FillScope::SliceXy, "XY"),
            (FillScope::SliceXz, "XZ"),
            (FillScope::SliceYz, "YZ"),
        ] {
            if segmented_button(ui, lbl, *scope == s, w).clicked() {
                *scope = s;
            }
        }
    });
}
