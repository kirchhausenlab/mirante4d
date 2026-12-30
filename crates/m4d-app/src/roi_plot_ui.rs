use crate::tooltips::{
    InteractiveSense, tip_allocate_interactive, tip_button_enabled, tip_checkbox, tip_combo_box,
};
use crate::widgets::selectable_value_item;
use egui::{Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, Vec2};
use m4d_annotations::RoiShape;
use m4d_viewer::{PlotData, PlotMetric, ViewerCommand, ViewerSession};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoiPlotMode {
    #[default]
    LineProfile,
    TimeSeries,
}

pub struct RoiPlotState {
    pub open: bool,
    pub mode: RoiPlotMode,
    pub live: bool,
    pub log_y: bool,
    pub metric: PlotMetric,
    pub time_series: Option<PlotData>,
    pub last_live_shape: Option<RoiShape>,
    pub last_live_t: Option<u32>,
    pub last_live_ch: Option<usize>,
    pub last_live_all_ch: bool,
    pub last_results_version: Option<u64>,
    pub last_results_sel: Option<usize>,
    pub last_ts_metric: Option<PlotMetric>,
    pub hovered_line_world: Option<glam::DVec3>,
}

impl Default for RoiPlotState {
    fn default() -> Self {
        Self {
            open: false,
            mode: RoiPlotMode::LineProfile,
            live: false,
            log_y: false,
            metric: PlotMetric::Mean,
            time_series: None,
            last_live_shape: None,
            last_live_t: None,
            last_live_ch: None,
            last_live_all_ch: false,
            last_results_version: None,
            last_results_sel: None,
            last_ts_metric: None,
            hovered_line_world: None,
        }
    }
}

impl RoiPlotState {
    pub fn reset(&mut self) {
        self.open = false;
        self.time_series = None;
        self.last_live_shape = None;
        self.last_live_t = None;
        self.last_live_ch = None;
        self.last_results_version = None;
        self.last_results_sel = None;
        self.last_ts_metric = None;
        self.hovered_line_world = None;
    }
}

pub enum RoiPlotAction {
    ExportCsv,
}

pub fn show_roi_plot_window(
    ctx: &egui::Context,
    plot_state: &mut RoiPlotState,
    session: &mut ViewerSession,
    enabled: bool,
) -> Option<RoiPlotAction> {
    if !plot_state.open {
        plot_state.hovered_line_world = None;
        return None;
    }
    let mut action = None;
    let mut open = plot_state.open;
    plot_state.hovered_line_world = None;

    let multi_t = session.state().timepoint_count > 1;
    if !multi_t && plot_state.mode == RoiPlotMode::TimeSeries {
        plot_state.mode = RoiPlotMode::LineProfile;
    }

    if plot_state.mode == RoiPlotMode::LineProfile && plot_state.live {
        let cur_shape = session.annotations().active_roi().map(|a| a.shape);
        let cur_t = session.displayed_timepoint();
        let cur_ch = session.state().active_channel;
        let all_ch = session.annotations().measure_config.measure_all_channels;
        if matches!(cur_shape, Some(RoiShape::Line { .. }))
            && (cur_shape != plot_state.last_live_shape
                || Some(cur_t) != plot_state.last_live_t
                || Some(cur_ch) != plot_state.last_live_ch
                || all_ch != plot_state.last_live_all_ch)
            && session.request_active_line_profile()
        {
            plot_state.last_live_shape = cur_shape;
            plot_state.last_live_t = Some(cur_t);
            plot_state.last_live_ch = Some(cur_ch);
            plot_state.last_live_all_ch = all_ch;
        }
    }

    let prev_mode = plot_state.mode;
    let title = match plot_state.mode {
        RoiPlotMode::LineProfile => "Plot Profile",
        RoiPlotMode::TimeSeries => "Time Series",
    };

    let r = ctx.content_rect();
    egui::Window::new(title)
        .id(egui::Id::unique("roi-plot-window"))
        .open(&mut open)
        .order(egui::Order::Middle)
        .enabled(enabled)
        .collapsible(false)
        .resizable(true)
        .default_pos(egui::Pos2::new(
            (r.left() + 300.0).min((r.right() - 456.0).max(16.0)),
            r.top() + 84.0,
        ))
        .default_size(Vec2::new(440.0, 290.0))
        .show(ctx, |ui| {
            let has_active_roi = session.annotations().active_roi().is_some();
            let active_is_line = matches!(
                session.annotations().active_roi().map(|a| a.shape),
                Some(RoiShape::Line { .. })
            );
            let has_saved_rois = !session.annotations().roi_records().is_empty();
            let measure_busy = session.annotations().is_measure_running();

            ui.horizontal(|ui| {
                selectable_value_item(
                    ui,
                    &mut plot_state.mode,
                    RoiPlotMode::LineProfile,
                    "Profile",
                    "Plot intensity along the active Line ROI",
                );
                if multi_t {
                    selectable_value_item(
                        ui,
                        &mut plot_state.mode,
                        RoiPlotMode::TimeSeries,
                        "Time Series",
                        "Plot ROI measurement values across timepoints",
                    );
                }
                ui.separator();
                if plot_state.mode == RoiPlotMode::LineProfile {
                    tip_checkbox(
                        ui,
                        &mut plot_state.live,
                        "Live",
                        "Auto-update while editing ROI or changing T",
                    );
                    if tip_button_enabled(
                        ui,
                        active_is_line,
                        "Refresh",
                        "Recompute intensity profile along the active Line ROI",
                    )
                    .clicked()
                        && session.request_active_line_profile()
                    {
                        plot_state.last_live_shape =
                            session.annotations().active_roi().map(|a| a.shape);
                        plot_state.last_live_t = Some(session.displayed_timepoint());
                        plot_state.last_live_ch = Some(session.state().active_channel);
                        plot_state.last_live_all_ch =
                            session.annotations().measure_config.measure_all_channels;
                    }
                    tip_checkbox(
                        ui,
                        &mut plot_state.log_y,
                        "Log Y",
                        "Use logarithmic vertical axis",
                    );
                } else {
                    tip_combo_box(
                        ui,
                        "ts-metric",
                        metric_label(plot_state.metric),
                        Some(96.0),
                        "Select measurement metric to plot over time",
                        |ui| {
                            for m in PlotMetric::ALL {
                                selectable_value_item(
                                    ui,
                                    &mut plot_state.metric,
                                    m,
                                    metric_label(m),
                                    "Plot this measurement metric over time",
                                );
                            }
                        },
                    );
                    if tip_button_enabled(
                        ui,
                        !measure_busy && (has_active_roi || has_saved_rois),
                        "Measure over T",
                        "Measure ROI across all timepoints",
                    )
                    .clicked()
                    {
                        if has_active_roi {
                            session.start_measure_active_roi(true);
                        } else {
                            session.start_measure_all_rois(true, true);
                        }
                    }
                }
            });

            if plot_state.mode == RoiPlotMode::TimeSeries {
                let res_ver = session.annotations().measure_results.version;
                let res_sel = session.annotations().measure_results.selected_row;
                let switched_to_ts = prev_mode != RoiPlotMode::TimeSeries;
                if switched_to_ts
                    || plot_state.last_results_version != Some(res_ver)
                    || plot_state.last_results_sel != res_sel
                    || plot_state.last_ts_metric != Some(plot_state.metric)
                {
                    plot_state.time_series = session.build_time_series_plot(plot_state.metric);
                    plot_state.last_results_version = Some(res_ver);
                    plot_state.last_results_sel = res_sel;
                    plot_state.last_ts_metric = Some(plot_state.metric);
                }
                let ts_pts = plot_state.time_series.as_ref().map_or(0, |pd| {
                    pd.series
                        .iter()
                        .map(|s| s.ys.iter().filter(|y| y.is_finite()).count())
                        .max()
                        .unwrap_or(0)
                });
                if switched_to_ts && ts_pts < 2 && !session.annotations().is_measure_running() {
                    if has_active_roi {
                        session.start_measure_active_roi(true);
                    } else if has_saved_rois {
                        session.start_measure_all_rois(true, true);
                    }
                }
            }

            let plot_data: Option<&PlotData> = match plot_state.mode {
                RoiPlotMode::LineProfile => session.annotations().last_live_plot(),
                RoiPlotMode::TimeSeries => plot_state.time_series.as_ref(),
            };

            ui.horizontal(|ui| {
                if tip_button_enabled(
                    ui,
                    plot_data.is_some(),
                    "Copy TSV",
                    "Copy plot values as tab-separated text",
                )
                .clicked()
                    && let Some(pd) = plot_data
                {
                    ui.ctx().copy_text(format_plot_tsv(pd));
                }
                if tip_button_enabled(
                    ui,
                    plot_data.is_some(),
                    "Export CSV...",
                    "Export plot values to a CSV file",
                )
                .clicked()
                {
                    action = Some(RoiPlotAction::ExportCsv);
                }
                let busy = match plot_state.mode {
                    RoiPlotMode::LineProfile => session.annotations().is_live_profile_pending(),
                    RoiPlotMode::TimeSeries => session.annotations().is_measure_running(),
                };
                if busy {
                    ui.spinner();
                }
            });

            let size = Vec2::new(
                ui.available_width().max(240.0),
                (ui.available_height() - 10.0).max(160.0),
            );
            let plot_tip = match plot_state.mode {
                RoiPlotMode::LineProfile => {
                    "Hover along the profile to inspect values and highlight position on the line"
                }
                RoiPlotMode::TimeSeries => "Hover to inspect values; click to jump to timepoint",
            };
            let (jump_t, _) = tip_allocate_interactive(
                ui,
                size,
                InteractiveSense::ClickAndDrag,
                plot_tip,
                |ui, rect, resp| {
                    let painter = ui.painter_at(rect);
                    painter.rect_filled(rect, 2.0, ui.visuals().extreme_bg_color);
                    let mut jump_t: Option<u32> = None;

                    if let Some(pd) = plot_data {
                        if let Some((hover_frac, hover_x)) = draw_chart(
                            &painter,
                            rect,
                            pd,
                            plot_state.log_y && plot_state.mode == RoiPlotMode::LineProfile,
                            resp.hover_pos(),
                            ui.visuals().text_color(),
                        ) {
                            match plot_state.mode {
                                RoiPlotMode::LineProfile => {
                                    let endpoints = match (pd.line_p0, pd.line_p1) {
                                        (Some(p0), Some(p1)) => Some((p0, p1)),
                                        _ => session.annotations().active_roi().and_then(|a| {
                                            if let RoiShape::Line { p0, p1, .. } = a.shape {
                                                Some((p0, p1))
                                            } else {
                                                None
                                            }
                                        }),
                                    };
                                    if let Some((p0, p1)) = endpoints {
                                        let a = glam::DVec3::from_array(p0);
                                        let b = glam::DVec3::from_array(p1);
                                        plot_state.hovered_line_world =
                                            Some(a.lerp(b, f64::from(hover_frac)));
                                    }
                                }
                                RoiPlotMode::TimeSeries => {
                                    if resp.clicked() && session.state().timepoint_count > 1 {
                                        let max_t =
                                            session.state().timepoint_count.saturating_sub(1);
                                        let t = if let Some(first) = pd.series.first()
                                            && !pd.timepoints.is_empty()
                                            && first.xs.len() == pd.timepoints.len()
                                        {
                                            first
                                                .xs
                                                .iter()
                                                .enumerate()
                                                .min_by(|(_, a), (_, b)| {
                                                    (*a - hover_x)
                                                        .abs()
                                                        .total_cmp(&(*b - hover_x).abs())
                                                })
                                                .map_or(0, |(idx, _)| pd.timepoints[idx].min(max_t))
                                        } else {
                                            ((hover_frac * max_t as f32).round() as u32).min(max_t)
                                        };
                                        jump_t = Some(t);
                                    }
                                }
                            }
                        }
                    } else {
                        painter.text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            "No data",
                            FontId::proportional(12.0),
                            ui.visuals().weak_text_color(),
                        );
                    }

                    (
                        jump_t,
                        egui::WidgetInfo::labeled(egui::Role::GenericContainer, true, "ROI plot"),
                    )
                },
            );
            if let Some(t) = jump_t {
                session.playback_mut().pause();
                session.dispatch(ViewerCommand::SetTimepoint(t));
            }
        });

    plot_state.open = open;
    action
}

pub fn format_plot_tsv(pd: &PlotData) -> String {
    let (headers, rows) = pd.to_export_table();
    m4d_annotations::format_table_tsv(
        &headers.iter().map(String::as_str).collect::<Vec<_>>(),
        &rows,
    )
}

fn metric_label(m: PlotMetric) -> &'static str {
    m.label()
}

fn draw_chart(
    painter: &egui::Painter,
    outer: Rect,
    pd: &PlotData,
    log_y: bool,
    hover_pos: Option<Pos2>,
    text_col: Color32,
) -> Option<(f32, f64)> {
    let plot_rect = Rect::from_min_max(
        Pos2::new(outer.left() + 52.0, outer.top() + 18.0),
        Pos2::new(outer.right() - 14.0, outer.bottom() - 32.0),
    );
    if plot_rect.width() <= 10.0 || plot_rect.height() <= 10.0 {
        return None;
    }

    let mut x_min = f64::INFINITY;
    let mut x_max = f64::NEG_INFINITY;
    let mut y_min = f64::INFINITY;
    let mut y_max = f64::NEG_INFINITY;
    let map_y = |y: f64| -> Option<f64> {
        if !y.is_finite() {
            return None;
        }
        if log_y {
            (y > 0.0).then(|| y.log10())
        } else {
            Some(y)
        }
    };
    for s in &pd.series {
        for (&x, &y) in s.xs.iter().zip(s.ys.iter()) {
            if x.is_finite() {
                x_min = x_min.min(x);
                x_max = x_max.max(x);
            }
            if let Some(yv) = map_y(y) {
                y_min = y_min.min(yv);
                y_max = y_max.max(yv);
            }
        }
    }
    if !x_min.is_finite() || !y_min.is_finite() {
        return None;
    }
    if (x_max - x_min).abs() < 1e-12 {
        x_min -= 0.5;
        x_max += 0.5;
    }
    if (y_max - y_min).abs() < 1e-12 {
        y_min -= 0.5;
        y_max += 0.5;
    }

    let axis_stroke = Stroke::new(1.0, text_col.gamma_multiply(0.4));
    painter.rect_stroke(plot_rect, 0.0, axis_stroke, egui::StrokeKind::Inside);

    let to_pos = |x: f64, yv: f64| -> Pos2 {
        let u = ((x - x_min) / (x_max - x_min)) as f32;
        let v = ((yv - y_min) / (y_max - y_min)) as f32;
        Pos2::new(
            plot_rect.left() + u * plot_rect.width(),
            plot_rect.bottom() - v * plot_rect.height(),
        )
    };

    for s in &pd.series {
        let col = Color32::from_rgb(
            (s.color_srgb[0] * 255.0) as u8,
            (s.color_srgb[1] * 255.0) as u8,
            (s.color_srgb[2] * 255.0) as u8,
        );
        let draw_markers = pd.is_time_series && s.xs.len() <= 100;
        let mut pts = Vec::with_capacity(s.xs.len());
        for (&x, &y) in s.xs.iter().zip(s.ys.iter()) {
            if let Some(yv) = map_y(y) {
                let p = to_pos(x, yv);
                if draw_markers {
                    painter.circle_filled(p, 2.5, col);
                }
                pts.push(p);
            } else {
                flush_run(painter, &mut pts, col);
            }
        }
        flush_run(painter, &mut pts, col);
    }

    let font = FontId::monospace(10.0);
    let y_lo_lbl = if log_y { 10.0f64.powf(y_min) } else { y_min };
    let y_hi_lbl = if log_y { 10.0f64.powf(y_max) } else { y_max };
    painter.text(
        Pos2::new(plot_rect.left() - 4.0, plot_rect.bottom()),
        Align2::RIGHT_BOTTOM,
        format!("{y_lo_lbl:.1}"),
        font.clone(),
        text_col,
    );
    painter.text(
        Pos2::new(plot_rect.left() - 4.0, plot_rect.top()),
        Align2::RIGHT_TOP,
        format!("{y_hi_lbl:.1}"),
        font.clone(),
        text_col,
    );
    painter.text(
        Pos2::new(plot_rect.left(), plot_rect.bottom() + 3.0),
        Align2::LEFT_TOP,
        format!("{x_min:.1}"),
        font.clone(),
        text_col,
    );
    painter.text(
        Pos2::new(plot_rect.right(), plot_rect.bottom() + 3.0),
        Align2::RIGHT_TOP,
        format!("{x_max:.1}"),
        font.clone(),
        text_col,
    );
    painter.text(
        Pos2::new(plot_rect.center().x, outer.bottom() - 4.0),
        Align2::CENTER_BOTTOM,
        &pd.x_label,
        font.clone(),
        text_col,
    );

    if pd.series.len() > 1 {
        let mut lx = plot_rect.right() - 4.0;
        let ly = plot_rect.top() + 4.0;
        for s in pd.series.iter().rev() {
            let col = Color32::from_rgb(
                (s.color_srgb[0] * 255.0) as u8,
                (s.color_srgb[1] * 255.0) as u8,
                (s.color_srgb[2] * 255.0) as u8,
            );
            let galley = painter.layout_no_wrap(s.name.clone(), font.clone(), text_col);
            let tw = galley.size().x;
            painter.galley(Pos2::new(lx - tw, ly), galley, text_col);
            painter.rect_filled(
                Rect::from_min_size(Pos2::new(lx - tw - 11.0, ly + 2.0), Vec2::splat(7.0)),
                1.0,
                col,
            );
            lx -= tw + 18.0;
        }
    }

    if let Some(pos) = hover_pos
        && plot_rect.contains(pos)
    {
        painter.line_segment(
            [
                Pos2::new(pos.x, plot_rect.top()),
                Pos2::new(pos.x, plot_rect.bottom()),
            ],
            Stroke::new(1.0, text_col.gamma_multiply(0.55)),
        );
        let frac = ((pos.x - plot_rect.left()) / plot_rect.width()).clamp(0.0, 1.0);
        let hover_x = x_min + f64::from(frac) * (x_max - x_min);
        let mut parts = vec![format!("x={hover_x:.2}")];
        for s in &pd.series {
            if let Some((_, &y)) =
                s.xs.iter()
                    .zip(s.ys.iter())
                    .min_by(|(a, _), (b, _)| (*a - hover_x).abs().total_cmp(&(*b - hover_x).abs()))
            {
                if y.is_finite() {
                    parts.push(format!("{}={y:.1}", s.name));
                } else if pd.is_time_series {
                    parts.push(format!("{}=—", s.name));
                }
            }
        }
        painter.text(
            Pos2::new(plot_rect.left(), outer.top() + 3.0),
            Align2::LEFT_TOP,
            parts.join("  "),
            font,
            text_col,
        );
        return Some((frac, hover_x));
    }
    None
}

fn flush_run(painter: &egui::Painter, pts: &mut Vec<Pos2>, col: Color32) {
    if pts.len() >= 2 {
        painter.add(Shape::line(std::mem::take(pts), Stroke::new(1.6, col)));
    } else if pts.len() == 1 {
        let p = pts.pop().unwrap();
        painter.circle_filled(p, 3.0, col);
    } else {
        pts.clear();
    }
}
