use crate::tooltips::{tip_button, tip_checkbox};
use m4d_viewer::MeasureConfig;

pub(crate) fn show_set_measurements_modal(
    ctx: &egui::Context,
    open: &mut bool,
    cfg: &mut MeasureConfig,
) {
    let mut keep = *open;
    egui::Window::new("Set Measurements")
        .order(egui::Order::Foreground)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_min_width(260.0);
            egui::Grid::new("set-measurements-grid")
                .num_columns(2)
                .spacing([18.0, 4.0])
                .show(ui, |ui| {
                    tip_checkbox(
                        ui,
                        &mut cfg.show_area,
                        "Area",
                        "Include 2D cross-sectional area column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_volume,
                        "Volume",
                        "Include 3D volume column",
                    );
                    ui.end_row();
                    tip_checkbox(
                        ui,
                        &mut cfg.show_perimeter,
                        "Perimeter",
                        "Include 2D perimeter column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_surface_area,
                        "Surface Area",
                        "Include 3D surface area column",
                    );
                    ui.end_row();
                    tip_checkbox(
                        ui,
                        &mut cfg.show_aspect_ratio,
                        "Aspect Ratio",
                        "Include major-to-minor axis aspect ratio column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_sphericity,
                        "Sphericity",
                        "Include 3D sphericity column",
                    );
                    ui.end_row();
                    tip_checkbox(
                        ui,
                        &mut cfg.show_length,
                        "Length",
                        "Include line ROI physical length column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_angle,
                        "Angle",
                        "Include line ROI orientation angle column",
                    );
                    ui.end_row();
                    tip_checkbox(
                        ui,
                        &mut cfg.show_count,
                        "Count",
                        "Include sampled voxel count column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_mean,
                        "Mean",
                        "Include mean intensity column",
                    );
                    ui.end_row();
                    tip_checkbox(
                        ui,
                        &mut cfg.show_stddev,
                        "StdDev",
                        "Include intensity standard deviation column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_min,
                        "Min",
                        "Include minimum intensity column",
                    );
                    ui.end_row();
                    tip_checkbox(
                        ui,
                        &mut cfg.show_max,
                        "Max",
                        "Include maximum intensity column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_median,
                        "Median",
                        "Include median intensity column",
                    );
                    ui.end_row();
                    tip_checkbox(
                        ui,
                        &mut cfg.show_mode,
                        "Mode",
                        "Include modal intensity column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_centroid,
                        "Centroid",
                        "Include physical centroid coordinate columns",
                    );
                    ui.end_row();
                    tip_checkbox(
                        ui,
                        &mut cfg.show_int_den,
                        "IntDen",
                        "Include calibrated integrated density column",
                    );
                    tip_checkbox(
                        ui,
                        &mut cfg.show_raw_int_den,
                        "RawIntDen",
                        "Include raw summed intensity column",
                    );
                    ui.end_row();
                });
            ui.separator();
            tip_checkbox(
                ui,
                &mut cfg.measure_all_channels,
                "All intensity channels",
                "Measure across all intensity channels instead of only the active channel",
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if tip_button(ui, "Close", "Close measurement column settings").clicked() {
                    keep = false;
                }
            });
        });
    *open = keep;
}
