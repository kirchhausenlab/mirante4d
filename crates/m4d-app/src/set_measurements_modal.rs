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
                    ui.checkbox(&mut cfg.show_area, "Area");
                    ui.checkbox(&mut cfg.show_volume, "Volume");
                    ui.end_row();
                    ui.checkbox(&mut cfg.show_perimeter, "Perimeter");
                    ui.checkbox(&mut cfg.show_surface_area, "Surface Area");
                    ui.end_row();
                    ui.checkbox(&mut cfg.show_aspect_ratio, "Aspect Ratio");
                    ui.checkbox(&mut cfg.show_sphericity, "Sphericity");
                    ui.end_row();
                    ui.checkbox(&mut cfg.show_length, "Length");
                    ui.checkbox(&mut cfg.show_angle, "Angle");
                    ui.end_row();
                    ui.checkbox(&mut cfg.show_count, "Count");
                    ui.checkbox(&mut cfg.show_mean, "Mean");
                    ui.end_row();
                    ui.checkbox(&mut cfg.show_stddev, "StdDev");
                    ui.checkbox(&mut cfg.show_min, "Min");
                    ui.end_row();
                    ui.checkbox(&mut cfg.show_max, "Max");
                    ui.checkbox(&mut cfg.show_median, "Median");
                    ui.end_row();
                    ui.checkbox(&mut cfg.show_mode, "Mode");
                    ui.checkbox(&mut cfg.show_centroid, "Centroid");
                    ui.end_row();
                    ui.checkbox(&mut cfg.show_int_den, "IntDen");
                    ui.checkbox(&mut cfg.show_raw_int_den, "RawIntDen");
                    ui.end_row();
                });
            ui.separator();
            ui.checkbox(&mut cfg.measure_all_channels, "All intensity channels");
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Close").clicked() {
                    keep = false;
                }
            });
        });
    *open = keep;
}
