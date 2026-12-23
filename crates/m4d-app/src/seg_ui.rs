use crate::annotation_list::{AnnotationListEvent, AnnotationListItem, show_annotation_list};
use crate::icons::{Icon, icon_button, toolbar_icon_button};
use crate::theme::{UiPalette, section_heading};
use crate::widgets::{
    labeled_row, labeled_slider_f32, labeled_slider_i32, segmented_button,
    show_color_swatch_popover, show_dual_range_slider,
};
use egui::RichText;
use m4d_annotations::{FillScope, LabelInfo};
use m4d_format::PhysicalUnit;
use m4d_viewer::{ChannelSelection, SegJobStatus, SegTool, ViewerCommand, ViewerSession};

pub enum SegUiAction {
    OpenCopyModal(u32),
    ConfirmClearAll(u32),
}

pub fn show_seg_panel(ui: &mut egui::Ui, session: &mut ViewerSession) -> Option<SegUiAction> {
    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());

    let channels = session.annotations().seg_channels();
    let Some(active_ch_id) = session.annotations().active_seg_channel else {
        if ui.button("Add segmentation channel").clicked()
            && let Ok(ch) = session
                .annotations_mut()
                .create_seg_channel("Segmentation 1")
        {
            session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
                ch.id,
            )));
            session.mark_all_dirty();
        }
        return action;
    };
    let Some(ch) = channels.iter().find(|c| c.id == active_ch_id).cloned() else {
        return action;
    };

    ui.horizontal(|ui| {
        let mut name = ch.name.clone();
        let edit_w = (ui.available_width() - 60.0).max(110.0);
        if ui
            .add_enabled(
                !ch.read_only,
                egui::TextEdit::singleline(&mut name).desired_width(edit_w),
            )
            .changed()
            && !name.trim().is_empty()
            && let Some(seg) = session.annotations_mut().seg_mut()
        {
            let _ = seg.rename_channel(ch.id, name.trim());
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let eye = if ch.visible { Icon::Eye } else { Icon::EyeOff };
            if icon_button(ui, eye, 24.0, ch.visible, true, "Toggle visibility").clicked() {
                let _ =
                    session
                        .annotations_mut()
                        .set_seg_channel_style(ch.id, !ch.visible, ch.opacity);
                session.mark_all_dirty();
            }
            if ch.read_only {
                ui.colored_label(pal.warn, "RO");
            } else if icon_button(ui, Icon::Trash, 24.0, false, true, "Remove channel").clicked() {
                let _ = session.annotations_mut().delete_seg_channel(ch.id);
                session.reconcile_selection();
                session.mark_all_dirty();
            }
        });
    });

    if ch.read_only && ui.button("Copy to editable...").clicked() {
        action = Some(SegUiAction::OpenCopyModal(ch.id));
    }

    let mut opa = ch.opacity;
    if labeled_slider_f32(
        ui,
        "Opacity",
        &mut opa,
        0.0..=1.0,
        |v| format!("{:.0}%", v * 100.0),
        false,
    ) {
        let _ = session
            .annotations_mut()
            .set_seg_channel_style(ch.id, ch.visible, opa);
        session.mark_all_dirty();
    }

    ui.add_space(4.0);
    ui.separator();
    ui.horizontal(|ui| {
        section_heading(ui, "Labels");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !ch.read_only && ui.small_button("Clear all").clicked() {
                action = Some(SegUiAction::ConfirmClearAll(ch.id));
            }
            if !ch.read_only && ui.small_button("Add label").clicked() {
                let _ = session.annotations_mut().allocate_label(None);
                session.mark_all_dirty();
            }
        });
    });

    let labels: Vec<LabelInfo> = session
        .annotations()
        .seg()
        .and_then(|s| s.list_labels(ch.id).ok())
        .unwrap_or_default();

    let items: Vec<AnnotationListItem> = labels
        .iter()
        .map(|l| AnnotationListItem {
            id: u32::from(l.label_id),
            index_label: format!("#{}", l.label_id),
            name: l.name.clone(),
            color_srgb: l.color_srgb,
            visible: l.visible,
            locked: l.locked,
        })
        .collect();
    let sel_id = Some(u32::from(session.annotations().active_label_id));

    if let Some(ev) = show_annotation_list(ui, &items, sel_id, ch.read_only) {
        match ev {
            AnnotationListEvent::Select(id) => {
                session.annotations_mut().active_label_id = id as u16;
            }
            AnnotationListEvent::ToggleVisible(id) => {
                if let Some(lbl) = labels.iter().find(|l| u32::from(l.label_id) == id) {
                    let _ = session.annotations_mut().set_label_visibility(
                        ch.id,
                        lbl.label_id,
                        !lbl.visible,
                    );
                    session.mark_all_dirty();
                }
            }
            AnnotationListEvent::ToggleLocked(id) => {
                if let Some(mut lbl) = labels.iter().find(|l| u32::from(l.label_id) == id).cloned()
                {
                    lbl.locked = !lbl.locked;
                    let _ = session.annotations_mut().update_label(&lbl);
                }
            }
            AnnotationListEvent::MoveUp(id) => {
                let _ = session.annotations_mut().reorder_label(id as u16, -1);
            }
            AnnotationListEvent::MoveDown(id) => {
                let _ = session.annotations_mut().reorder_label(id as u16, 1);
            }
            AnnotationListEvent::Delete(id) => {
                let _ = session.annotations_mut().delete_label(id as u16);
                session.mark_all_dirty();
            }
        }
    }

    let playing = session.playback().is_playing();
    if let Some(mut active_lbl) = labels
        .iter()
        .find(|l| l.label_id == session.annotations().active_label_id)
        .cloned()
    {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let edit_w = (ui.available_width() - 36.0).max(110.0);
            if ui
                .add_enabled(
                    !ch.read_only,
                    egui::TextEdit::singleline(&mut active_lbl.name).desired_width(edit_w),
                )
                .changed()
            {
                let _ = session.annotations_mut().update_label(&active_lbl);
            }
            if show_color_swatch_popover(
                ui,
                "seg-lbl-color",
                &mut active_lbl.color_srgb,
                !ch.read_only,
            ) {
                let _ = session.annotations_mut().update_label(&active_lbl);
                session.mark_all_dirty();
            }
        });
        if !ch.read_only
            && ui
                .add_enabled(
                    !active_lbl.locked && !playing,
                    egui::Button::new("Clear label at this timepoint")
                        .min_size(egui::vec2(ui.available_width(), 24.0)),
                )
                .clicked()
        {
            let t = session.state().timepoint;
            let _ = session
                .annotations_mut()
                .clear_label_at_t(active_lbl.label_id, t);
            session.mark_all_dirty();
        }
    }

    ui.add_space(6.0);
    ui.separator();
    section_heading(ui, "Tools");
    let tool = session.annotations().seg_tool;
    let is_paint = matches!(
        tool,
        SegTool::PaintBrush | SegTool::PaintFill | SegTool::ExpandShrink
    );
    let is_erase = matches!(tool, SegTool::EraseBrush | SegTool::EraseFill);
    let (can_undo, can_redo) = session
        .annotations()
        .seg()
        .map(|s| (s.undo_history().can_undo(), s.undo_history().can_redo()))
        .unwrap_or((false, false));

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        if toolbar_icon_button(
            ui,
            Icon::Hand,
            30.0,
            tool == SegTool::Hand,
            true,
            "Hand (navigate)",
        )
        .clicked()
        {
            session.annotations_mut().seg_tool = SegTool::Hand;
        }
        if toolbar_icon_button(
            ui,
            Icon::Brush,
            30.0,
            is_paint,
            !ch.read_only,
            "Paint (Ctrl+Left)",
        )
        .clicked()
            && !is_paint
        {
            session.annotations_mut().seg_tool = SegTool::PaintBrush;
        }
        if toolbar_icon_button(
            ui,
            Icon::Eraser,
            30.0,
            is_erase,
            !ch.read_only,
            "Erase (Ctrl+Left)",
        )
        .clicked()
            && !is_erase
        {
            session.annotations_mut().seg_tool = SegTool::EraseBrush;
        }
        if toolbar_icon_button(
            ui,
            Icon::Pipette,
            30.0,
            tool == SegTool::PickLabel,
            true,
            "Pick label (Ctrl+Left)",
        )
        .clicked()
        {
            session.annotations_mut().seg_tool = SegTool::PickLabel;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let stroke_active = session.annotations().has_active_seg_stroke();
            if toolbar_icon_button(
                ui,
                Icon::Redo,
                30.0,
                false,
                !ch.read_only && can_redo && !stroke_active,
                "Redo (Ctrl+Shift+Z)",
            )
            .clicked()
                && session.annotations_mut().redo_seg().unwrap_or(false)
            {
                session.mark_all_dirty();
            }
            if toolbar_icon_button(
                ui,
                Icon::Undo,
                30.0,
                false,
                !ch.read_only && can_undo && !stroke_active,
                "Undo (Ctrl+Z)",
            )
            .clicked()
                && session.annotations_mut().undo_seg().unwrap_or(false)
            {
                session.mark_all_dirty();
            }
        });
    });

    let tool = session.annotations().seg_tool;
    if !ch.read_only {
        if matches!(
            tool,
            SegTool::PaintBrush | SegTool::PaintFill | SegTool::ExpandShrink
        ) {
            let sub_w = ((ui.available_width() - 8.0) / 3.0).max(50.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if segmented_button(ui, "Brush", tool == SegTool::PaintBrush, sub_w).clicked() {
                    session.annotations_mut().seg_tool = SegTool::PaintBrush;
                }
                if segmented_button(ui, "Fill", tool == SegTool::PaintFill, sub_w).clicked() {
                    session.annotations_mut().seg_tool = SegTool::PaintFill;
                }
                if segmented_button(ui, "Morph", tool == SegTool::ExpandShrink, sub_w)
                    .on_hover_text("Expand / Shrink")
                    .clicked()
                {
                    session.annotations_mut().seg_tool = SegTool::ExpandShrink;
                }
            });
        } else if matches!(tool, SegTool::EraseBrush | SegTool::EraseFill) {
            let sub_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if segmented_button(ui, "Brush", tool == SegTool::EraseBrush, sub_w).clicked() {
                    session.annotations_mut().seg_tool = SegTool::EraseBrush;
                }
                if segmented_button(ui, "Fill", tool == SegTool::EraseFill, sub_w).clicked() {
                    session.annotations_mut().seg_tool = SegTool::EraseFill;
                }
            });
        }

        let cur_t = session.state().timepoint;
        let intensity_labels: Vec<String> = session
            .manifest()
            .channels
            .iter()
            .map(|c| c.label.clone())
            .collect();
        let min_sp = session
            .manifest()
            .effective_spacing_micrometers()
            .into_iter()
            .fold(f64::INFINITY, f64::min)
            .max(1e-4);

        let phys_unit = session
            .state()
            .effective_physical_unit(session.manifest())
            .unwrap_or(PhysicalUnit::Micrometer);
        let um_per_unit = phys_unit.micrometers_per_unit();
        let unit_sym = phys_unit.symbol();
        let active_lbl_editable = labels
            .iter()
            .any(|l| l.label_id == session.annotations().active_label_id && !l.locked);
        let ann = session.annotations_mut();
        ui.add_space(4.0);
        match ann.seg_tool {
            SegTool::PaintBrush | SegTool::EraseBrush => {
                let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if segmented_button(ui, "2D", !ann.brush_3d, half_w).clicked() {
                        ann.brush_3d = false;
                    }
                    if segmented_button(ui, "3D", ann.brush_3d, half_w).clicked() {
                        ann.brush_3d = true;
                    }
                });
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
                if ann.seg_tool == SegTool::PaintBrush {
                    ui.checkbox(&mut ann.brush_overwrite_others, "Overwrite other labels");
                } else {
                    ui.checkbox(&mut ann.erase_any_label, "Erase any label");
                }
            }
            SegTool::PaintFill => {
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
                                if ui
                                    .selectable_label(
                                        ann.fill_source_channel.is_none(),
                                        "Auto (picked)",
                                    )
                                    .clicked()
                                {
                                    ann.fill_source_channel = None;
                                }
                                for (idx, name) in intensity_labels.iter().enumerate() {
                                    if ui
                                        .selectable_label(
                                            ann.fill_source_channel == Some(idx),
                                            name,
                                        )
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
                    ann.fill_abs_high_pct =
                        ann.fill_abs_high_pct.clamp(ann.fill_abs_low_pct, 100.0);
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
            SegTool::EraseFill => {
                ui.checkbox(&mut ann.erase_any_label, "Erase any label");
                show_fill_scope_row(ui, &mut ann.fill_scope);
            }
            SegTool::ExpandShrink => {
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
            SegTool::Hand | SegTool::PickLabel => {}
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

    action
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
