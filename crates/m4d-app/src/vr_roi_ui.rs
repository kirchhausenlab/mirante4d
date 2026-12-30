use crate::theme::UiPalette;
use crate::widgets::{segmented_button, selectable_item};
use egui::{Color32, RichText};
use m4d_viewer::{ActiveTool, RoiToolKind, ViewerCommand, ViewerSession};

pub enum VrRoiUiAction {
    ConfirmClearAll,
    Error(String),
}

pub fn draw_vr_rois_tab(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    pal: &UiPalette,
) -> Option<VrRoiUiAction> {
    let mut action = None;
    let active_tool = session.state().active_tool;
    let third_w = ((ui.available_width() - 8.0) / 3.0).max(52.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (kind, lbl) in [
            (RoiToolKind::Line, "Line"),
            (RoiToolKind::Box, "Box"),
            (RoiToolKind::Ellipsoid, "Ell"),
        ] {
            let sel = active_tool == ActiveTool::Roi(kind);
            if segmented_button(ui, lbl, sel, third_w).clicked() {
                let next = if sel {
                    ActiveTool::Hand
                } else {
                    ActiveTool::Roi(kind)
                };
                session.dispatch(ViewerCommand::SetActiveTool(next));
            }
        }
    });

    let active_opt = session.annotations().active_roi().cloned();
    let linked_id = active_opt.as_ref().and_then(|a| a.linked_saved_id);
    let active_locked = session.annotations().is_active_roi_locked();
    let records = session.annotations().roi_records();
    let measure_busy = session.annotations().is_measure_running();

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if ui
            .add_enabled(active_opt.is_some(), egui::Button::new("Add"))
            .clicked()
        {
            match session.annotations_mut().add_active_roi_to_manager() {
                Ok(_) => session.mark_all_dirty(),
                Err(err) => action = Some(VrRoiUiAction::Error(err.to_string())),
            }
        }
        if ui
            .add_enabled(
                linked_id.is_some() && !active_locked,
                egui::Button::new("Update"),
            )
            .clicked()
        {
            match session.annotations_mut().update_linked_roi_from_active() {
                Ok(_) => session.mark_all_dirty(),
                Err(err) => action = Some(VrRoiUiAction::Error(err.to_string())),
            }
        }
        let measure_lbl = if measure_busy {
            "Measuring…"
        } else {
            "Measure"
        };
        if ui
            .add_enabled(
                !measure_busy && active_opt.is_some(),
                egui::Button::new(measure_lbl),
            )
            .clicked()
        {
            session.start_measure_active_roi(false);
        }
        if ui
            .add_enabled(!records.is_empty(), egui::Button::new("Clear"))
            .clicked()
        {
            action = Some(VrRoiUiAction::ConfirmClearAll);
        }
    });

    ui.horizontal(|ui| {
        let mut show_all = session.annotations().show_all_rois;
        if ui.checkbox(&mut show_all, "Show All").changed() {
            session.annotations_mut().show_all_rois = show_all;
            session.mark_all_dirty();
        }
    });

    ui.separator();
    for rec in &records {
        let is_sel = linked_id == Some(rec.id);
        ui.horizontal(|ui| {
            let (sr, _) = ui.allocate_exact_size(egui::Vec2::splat(10.0), egui::Sense::hover());
            ui.painter().rect_filled(
                sr,
                2.0,
                Color32::from_rgb(rec.color_rgb[0], rec.color_rgb[1], rec.color_rgb[2]),
            );
            if selectable_item(ui, is_sel, &rec.name).clicked() {
                session.select_saved_roi(rec.id, false);
            }
        });
    }

    let cfg = session.annotations().measure_config.clone();
    let table = &session.annotations().measure_results;
    if !table.rows.is_empty() {
        let (_, table_rows) = table.to_export_table(&cfg);
        ui.separator();
        ui.label(RichText::new("Results").strong().color(pal.text_primary));
        for row in table_rows.iter().rev().take(8) {
            ui.label(
                RichText::new(row.join(" | "))
                    .monospace()
                    .size(10.5)
                    .color(pal.text_secondary),
            );
        }
    }

    action
}
