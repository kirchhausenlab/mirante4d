use crate::tooltips::{
    tip_button, tip_button_enabled, tip_button_enabled_shortcut, tip_menu_button,
};
use crate::viewer_bar::TopBarAction;
use m4d_viewer::ViewerSession;

pub(crate) fn draw_left_menus(
    ui: &mut egui::Ui,
    session: &ViewerSession,
    is_temporary: bool,
    active_drag_or_stroke: bool,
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

    tip_menu_button(
        ui,
        "File",
        "File operations, annotations I/O, screenshots, and quit",
        |ui| {
            ui.set_min_width(184.0);
            tip_menu_button(ui, "ROIs", "Load, save, import, or export ROIs", |ui| {
                ui.set_min_width(184.0);
                if tip_button_enabled(
                    ui,
                    !measure_busy,
                    "Load SQLite...",
                    "Load ROIs from an SQLite annotation file",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::LoadRoisSqlite);
                    ui.close();
                }
                if tip_button_enabled(
                    ui,
                    has_saved_rois,
                    "Save",
                    "Save ROIs to the current SQLite file",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::SaveRoisSqlite);
                    ui.close();
                }
                if tip_button_enabled(
                    ui,
                    has_saved_rois,
                    "Save as...",
                    "Save ROIs to a new SQLite file",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::SaveRoisSqliteAs);
                    ui.close();
                }
                ui.separator();
                if tip_button(
                    ui,
                    "Import Fiji (.roi / .zip)...",
                    "Import ROIs from ImageJ/Fiji .roi or .zip files",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::ImportFijiRois);
                    ui.close();
                }
                if tip_button_enabled(
                    ui,
                    has_saved_rois || has_active_roi,
                    "Export Fiji (.roi / .zip)...",
                    "Export ROIs to an ImageJ/Fiji .roi or .zip archive",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::ExportFijiRois);
                    ui.close();
                }
            });
            tip_menu_button(ui, "Tracks", "Load, save, import, or export tracks", |ui| {
                ui.set_min_width(148.0);
                if tip_button_enabled(
                    ui,
                    !seg_busy,
                    "Load...",
                    "Load tracks from an SQLite annotation file",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::LoadTracksSqlite);
                    ui.close();
                }
                if tip_button_enabled(
                    ui,
                    has_track_channels && !seg_busy,
                    "Save",
                    "Save tracks to the current SQLite file",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::SaveTracksSqlite);
                    ui.close();
                }
                if tip_button_enabled(
                    ui,
                    has_track_channels && !seg_busy,
                    "Save as...",
                    "Save tracks to a new SQLite file",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::SaveTracksSqliteAs);
                    ui.close();
                }
                ui.separator();
                if tip_button_enabled(
                    ui,
                    !seg_busy,
                    "Import CSV...",
                    "Import tracks from a TrackMate or Napari CSV file",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::ImportTracksCsv);
                    ui.close();
                }
                if tip_button_enabled(
                    ui,
                    has_active_track && !seg_busy,
                    "Export CSV...",
                    "Export active tracks channel to CSV",
                )
                .clicked()
                {
                    *action = Some(TopBarAction::ExportTracksCsv);
                    ui.close();
                }
            });
            tip_menu_button(
                ui,
                "Segmentation",
                "Load, save, or export segmentation labels",
                |ui| {
                    ui.set_min_width(148.0);
                    if tip_button_enabled(
                        ui,
                        !seg_busy,
                        "Load...",
                        "Load segmentation channels from an SQLite file",
                    )
                    .clicked()
                    {
                        *action = Some(TopBarAction::LoadSegSqlite);
                        ui.close();
                    }
                    if tip_button_enabled(
                        ui,
                        has_seg_channels && !seg_busy,
                        "Save",
                        "Save segmentation channels to the current SQLite file",
                    )
                    .clicked()
                    {
                        *action = Some(TopBarAction::SaveSegSqlite);
                        ui.close();
                    }
                    if tip_button_enabled(
                        ui,
                        has_seg_channels && !seg_busy,
                        "Save as...",
                        "Save segmentation channels to a new SQLite file",
                    )
                    .clicked()
                    {
                        *action = Some(TopBarAction::SaveSegSqliteAs);
                        ui.close();
                    }
                    ui.separator();
                    if tip_button_enabled(
                        ui,
                        has_active_seg && !seg_busy,
                        "Export TIFF...",
                        "Export active segmentation channel as a TIFF label stack",
                    )
                    .clicked()
                    {
                        *action = Some(TopBarAction::OpenExportSegTiff);
                        ui.close();
                    }
                },
            );
            ui.separator();
            if is_temporary
                && tip_button_enabled(
                    ui,
                    !seg_busy && !stroke_active,
                    "Save dataset as...",
                    "Save this temporary dataset permanently to disk",
                )
                .clicked()
            {
                *action = Some(TopBarAction::SaveTempDataset);
                ui.close();
            }
            if tip_button(
                ui,
                "Save screenshot...",
                "Export the active viewport panel as a PNG image",
            )
            .clicked()
            {
                *action = Some(TopBarAction::Screenshot);
                ui.close();
            }
            ui.separator();
            if tip_button(ui, "Quit", "Close Mirante4D").clicked() {
                *action = Some(TopBarAction::Quit);
                ui.close();
            }
        },
    );

    tip_menu_button(ui, "Edit", "Undo and redo annotation edits", |ui| {
        ui.set_min_width(168.0);
        if tip_button_enabled_shortcut(
            ui,
            can_undo && !active_drag_or_stroke,
            "Undo",
            "Ctrl+Z",
            "Undo last edit (Ctrl+Z)",
        )
        .clicked()
        {
            *action = Some(TopBarAction::Undo);
            ui.close();
        }
        if tip_button_enabled_shortcut(
            ui,
            can_redo && !active_drag_or_stroke,
            "Redo",
            "Ctrl+Shift+Z",
            "Redo last edit (Ctrl+Shift+Z)",
        )
        .clicked()
        {
            *action = Some(TopBarAction::Redo);
            ui.close();
        }
    });

    tip_menu_button(
        ui,
        "Analyze",
        "Measure ROIs, segmentation labels, and intensity profiles",
        |ui| {
            ui.set_min_width(196.0);
            if tip_button_enabled_shortcut(
                ui,
                !measure_busy && (has_active_roi || has_saved_rois || has_active_seg),
                "Measure",
                "M",
                "Measure the active ROI or selected segmentation label",
            )
            .clicked()
            {
                *action = Some(TopBarAction::Measure);
                ui.close();
            }
            if tip_button_enabled(
                ui,
                !measure_busy && has_saved_rois,
                "Measure All",
                "Measure all saved ROIs at the current timepoint",
            )
            .clicked()
            {
                *action = Some(TopBarAction::MeasureAll);
                ui.close();
            }
            if tip_button_enabled(
                ui,
                !measure_busy && multi_t && (has_active_roi || has_saved_rois),
                "Measure over T",
                "Measure active or saved ROIs across all timepoints",
            )
            .clicked()
            {
                *action = Some(TopBarAction::MeasureOverT);
                ui.close();
            }
            if tip_button_enabled_shortcut(
                ui,
                active_is_line,
                "Plot Profile",
                "K",
                "Plot intensity profile along the active Line ROI",
            )
            .clicked()
            {
                *action = Some(TopBarAction::PlotProfile);
                ui.close();
            }
            ui.separator();
            if tip_button_enabled(
                ui,
                !measure_busy && has_active_seg && !stroke_active && !seg_busy,
                "Measure Seg Label",
                "Measure volume and intensity statistics for the selected segmentation label",
            )
            .clicked()
            {
                *action = Some(TopBarAction::MeasureSegLabel);
                ui.close();
            }
            if tip_button_enabled(
                ui,
                !measure_busy && has_active_seg && !stroke_active && !seg_busy,
                "Measure All Seg Labels",
                "Measure volume and intensity statistics for all labels in the active segmentation channel",
            )
            .clicked()
            {
                *action = Some(TopBarAction::MeasureAllSegLabels);
                ui.close();
            }
            ui.separator();
            if tip_button(ui, "ROI Manager", "Show or hide the ROI Manager window").clicked() {
                *action = Some(TopBarAction::ToggleRoiManager);
                ui.close();
            }
            if tip_button(ui, "Results", "Show or hide the measurement Results table").clicked() {
                *action = Some(TopBarAction::ToggleRoiResults);
                ui.close();
            }
            if tip_button(
                ui,
                "Set Measurements...",
                "Configure which statistics are included in measurements",
            )
            .clicked()
            {
                *action = Some(TopBarAction::OpenSetMeasurements);
                ui.close();
            }
        },
    );

    tip_menu_button(
        ui,
        "Help",
        "Keyboard shortcuts, navigation controls, and application info",
        |ui| {
            ui.set_min_width(132.0);
            if tip_button(ui, "Controls", "Show keyboard and mouse controls reference").clicked() {
                *action = Some(TopBarAction::ShowControlsWindow);
                ui.close();
            }
            if tip_button(ui, "About", "Show Mirante4D version and information").clicked() {
                *action = Some(TopBarAction::ShowAboutWindow);
                ui.close();
            }
        },
    );
}
