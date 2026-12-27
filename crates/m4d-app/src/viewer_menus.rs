use crate::viewer_bar::TopBarAction;
use m4d_viewer::ViewerSession;

pub(crate) fn draw_left_menus(
    ui: &mut egui::Ui,
    session: &ViewerSession,
    is_temporary: bool,
    action: &mut Option<TopBarAction>,
) {
    let seg_busy = session.annotations().is_seg_job_running();
    let measure_busy = session.annotations().is_measure_running();
    let stroke_active = session.annotations().has_active_seg_stroke();
    let has_seg_channels = !session.annotations().seg_channels().is_empty();
    let has_track_channels = !session.annotations().track_channels().is_empty();
    let has_active_seg = session.annotations().active_seg_channel.is_some();
    let has_active_track = session.annotations().active_track_channel.is_some();
    let has_active_roi = session.annotations().active_roi().is_some();
    let active_is_line = matches!(
        session.annotations().active_roi().map(|a| a.shape),
        Some(m4d_annotations::RoiShape::Line { .. })
    );
    let has_saved_rois = !session.annotations().roi_records().is_empty();
    let can_undo = session.annotations().can_undo_any();
    let can_redo = session.annotations().can_redo_any();
    let multi_t = session.state().timepoint_count > 1;

    ui.menu_button("File", |ui| {
        ui.set_min_width(184.0);
        ui.menu_button("ROIs", |ui| {
            ui.set_min_width(184.0);
            if ui
                .add_enabled(!measure_busy, egui::Button::new("Load SQLite..."))
                .clicked()
            {
                *action = Some(TopBarAction::LoadRoisSqlite);
                ui.close();
            }
            if ui
                .add_enabled(has_saved_rois, egui::Button::new("Save"))
                .clicked()
            {
                *action = Some(TopBarAction::SaveRoisSqlite);
                ui.close();
            }
            if ui
                .add_enabled(has_saved_rois, egui::Button::new("Save as..."))
                .clicked()
            {
                *action = Some(TopBarAction::SaveRoisSqliteAs);
                ui.close();
            }
            ui.separator();
            if ui.button("Import Fiji (.roi / .zip)...").clicked() {
                *action = Some(TopBarAction::ImportFijiRois);
                ui.close();
            }
            if ui
                .add_enabled(
                    has_saved_rois || has_active_roi,
                    egui::Button::new("Export Fiji (.roi / .zip)..."),
                )
                .clicked()
            {
                *action = Some(TopBarAction::ExportFijiRois);
                ui.close();
            }
        });
        ui.menu_button("Tracks", |ui| {
            ui.set_min_width(148.0);
            if ui
                .add_enabled(!seg_busy, egui::Button::new("Load..."))
                .clicked()
            {
                *action = Some(TopBarAction::LoadTracksSqlite);
                ui.close();
            }
            if ui
                .add_enabled(has_track_channels && !seg_busy, egui::Button::new("Save"))
                .clicked()
            {
                *action = Some(TopBarAction::SaveTracksSqlite);
                ui.close();
            }
            if ui
                .add_enabled(
                    has_track_channels && !seg_busy,
                    egui::Button::new("Save as..."),
                )
                .clicked()
            {
                *action = Some(TopBarAction::SaveTracksSqliteAs);
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(!seg_busy, egui::Button::new("Import CSV..."))
                .clicked()
            {
                *action = Some(TopBarAction::ImportTracksCsv);
                ui.close();
            }
            if ui
                .add_enabled(
                    has_active_track && !seg_busy,
                    egui::Button::new("Export CSV..."),
                )
                .clicked()
            {
                *action = Some(TopBarAction::ExportTracksCsv);
                ui.close();
            }
        });
        ui.menu_button("Segmentation", |ui| {
            ui.set_min_width(148.0);
            if ui
                .add_enabled(!seg_busy, egui::Button::new("Load..."))
                .clicked()
            {
                *action = Some(TopBarAction::LoadSegSqlite);
                ui.close();
            }
            if ui
                .add_enabled(has_seg_channels && !seg_busy, egui::Button::new("Save"))
                .clicked()
            {
                *action = Some(TopBarAction::SaveSegSqlite);
                ui.close();
            }
            if ui
                .add_enabled(
                    has_seg_channels && !seg_busy,
                    egui::Button::new("Save as..."),
                )
                .clicked()
            {
                *action = Some(TopBarAction::SaveSegSqliteAs);
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(
                    has_active_seg && !seg_busy,
                    egui::Button::new("Export TIFF..."),
                )
                .clicked()
            {
                *action = Some(TopBarAction::OpenExportSegTiff);
                ui.close();
            }
        });
        ui.separator();
        if is_temporary
            && ui
                .add_enabled(
                    !seg_busy && !stroke_active,
                    egui::Button::new("Save dataset as..."),
                )
                .clicked()
        {
            *action = Some(TopBarAction::SaveTempDataset);
            ui.close();
        }
        if ui.button("Save screenshot...").clicked() {
            *action = Some(TopBarAction::Screenshot);
            ui.close();
        }
        ui.separator();
        if ui.button("Quit").clicked() {
            *action = Some(TopBarAction::Quit);
            ui.close();
        }
    });

    ui.menu_button("Edit", |ui| {
        ui.set_min_width(168.0);
        if ui
            .add_enabled(
                can_undo && !stroke_active,
                egui::Button::new("Undo").shortcut_text("Ctrl+Z"),
            )
            .clicked()
        {
            *action = Some(TopBarAction::Undo);
            ui.close();
        }
        if ui
            .add_enabled(
                can_redo && !stroke_active,
                egui::Button::new("Redo").shortcut_text("Ctrl+Shift+Z"),
            )
            .clicked()
        {
            *action = Some(TopBarAction::Redo);
            ui.close();
        }
    });

    ui.menu_button("Analyze", |ui| {
        ui.set_min_width(196.0);
        if ui
            .add_enabled(
                !measure_busy && (has_active_roi || has_saved_rois || has_active_seg),
                egui::Button::new("Measure").shortcut_text("M"),
            )
            .clicked()
        {
            *action = Some(TopBarAction::Measure);
            ui.close();
        }
        if ui
            .add_enabled(
                !measure_busy && has_saved_rois,
                egui::Button::new("Measure All"),
            )
            .clicked()
        {
            *action = Some(TopBarAction::MeasureAll);
            ui.close();
        }
        if ui
            .add_enabled(
                !measure_busy && multi_t && (has_active_roi || has_saved_rois),
                egui::Button::new("Measure over T"),
            )
            .clicked()
        {
            *action = Some(TopBarAction::MeasureOverT);
            ui.close();
        }
        if ui
            .add_enabled(
                active_is_line,
                egui::Button::new("Plot Profile").shortcut_text("K"),
            )
            .clicked()
        {
            *action = Some(TopBarAction::PlotProfile);
            ui.close();
        }
        ui.separator();
        if ui
            .add_enabled(
                !measure_busy && has_active_seg && !stroke_active && !seg_busy,
                egui::Button::new("Measure Seg Label"),
            )
            .clicked()
        {
            *action = Some(TopBarAction::MeasureSegLabel);
            ui.close();
        }
        if ui
            .add_enabled(
                !measure_busy && has_active_seg && !stroke_active && !seg_busy,
                egui::Button::new("Measure All Seg Labels"),
            )
            .clicked()
        {
            *action = Some(TopBarAction::MeasureAllSegLabels);
            ui.close();
        }
        ui.separator();
        if ui.button("ROI Manager").clicked() {
            *action = Some(TopBarAction::ToggleRoiManager);
            ui.close();
        }
        if ui.button("Results").clicked() {
            *action = Some(TopBarAction::ToggleRoiResults);
            ui.close();
        }
        if ui.button("Set Measurements...").clicked() {
            *action = Some(TopBarAction::OpenSetMeasurements);
            ui.close();
        }
    });

    ui.menu_button("Help", |ui| {
        ui.set_min_width(132.0);
        if ui.button("Controls").clicked() {
            *action = Some(TopBarAction::ShowControlsWindow);
            ui.close();
        }
        if ui.button("About").clicked() {
            *action = Some(TopBarAction::ShowAboutWindow);
            ui.close();
        }
    });
}
