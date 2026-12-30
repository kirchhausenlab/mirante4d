use crate::theme::UiPalette;
use crate::tooltips::{allocate_hover_exact_size, tip_button_enabled, tip_checkbox};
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
        for (kind, lbl, tip) in [
            (RoiToolKind::Line, "Line", "Draw a 3D Line ROI"),
            (RoiToolKind::Box, "Box", "Draw a 3D Box ROI"),
            (RoiToolKind::Ellipsoid, "Ell", "Draw a 3D Ellipsoid ROI"),
        ] {
            let sel = active_tool == ActiveTool::Roi(kind);
            if segmented_button(ui, lbl, sel, third_w, tip).clicked() {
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
        if tip_button_enabled(
            ui,
            active_opt.is_some(),
            "Add",
            "Save the active ROI to ROI Manager",
        )
        .clicked()
        {
            match session.annotations_mut().add_active_roi_to_manager() {
                Ok(_) => session.mark_all_dirty(),
                Err(err) => action = Some(VrRoiUiAction::Error(err.to_string())),
            }
        }
        if tip_button_enabled(
            ui,
            linked_id.is_some() && !active_locked,
            "Update",
            "Update the linked saved ROI with the active geometry",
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
        if tip_button_enabled(
            ui,
            !measure_busy && active_opt.is_some(),
            measure_lbl,
            "Measure intensity and geometry of the active ROI",
        )
        .clicked()
        {
            session.start_measure_active_roi(false);
        }
        if tip_button_enabled(ui, !records.is_empty(), "Clear", "Clear all unlocked ROIs").clicked()
        {
            action = Some(VrRoiUiAction::ConfirmClearAll);
        }
    });

    ui.horizontal(|ui| {
        let mut show_all = session.annotations().show_all_rois;
        if tip_checkbox(
            ui,
            &mut show_all,
            "Show All",
            "Show all saved ROIs simultaneously in 3D",
        )
        .changed()
        {
            session.annotations_mut().show_all_rois = show_all;
            session.mark_all_dirty();
        }
    });

    ui.separator();
    for rec in &records {
        let is_sel = linked_id == Some(rec.id);
        ui.horizontal(|ui| {
            let (sr, _) = allocate_hover_exact_size(ui, egui::Vec2::splat(10.0));
            ui.painter().rect_filled(
                sr,
                2.0,
                Color32::from_rgb(rec.color_rgb[0], rec.color_rgb[1], rec.color_rgb[2]),
            );
            let tip = format!("Select ROI {}", rec.name);
            if selectable_item(ui, is_sel, &rec.name, &tip).clicked() {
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
