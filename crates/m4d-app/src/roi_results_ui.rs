use crate::theme::{UiPalette, semibold_family};
use crate::tooltips::{
    InteractiveSense, allocate_hover_exact_size, tip_allocate_interactive, tip_button,
    tip_button_enabled,
};
use egui::{Align2, FontId, Pos2, Rect, Stroke, Vec2};
use m4d_viewer::{
    MeasureConfig, MeasureResultsTable, MeasureSourceRef, ViewerCommand, ViewerSession,
};

const CELL_PAD_X: f32 = 10.0;
const HEADER_H: f32 = 24.0;
const ROW_H: f32 = 22.0;

pub enum RoiResultsAction {
    ExportCsv,
    PlotOverT,
    OpenSetMeasurements,
}

pub fn show_roi_results_window(
    ctx: &egui::Context,
    open: &mut bool,
    session: &mut ViewerSession,
    enabled: bool,
) -> Option<RoiResultsAction> {
    if !*open {
        return None;
    }
    let mut action = None;
    let mut is_open = *open;

    let r = ctx.content_rect();
    egui::Window::new("Results")
        .open(&mut is_open)
        .order(egui::Order::Middle)
        .enabled(enabled)
        .collapsible(false)
        .resizable(true)
        .default_pos(egui::Pos2::new(
            (r.left() + 280.0).min((r.right() - 796.0).max(16.0)),
            (r.bottom() - 340.0).max(r.top() + 84.0),
        ))
        .default_size(Vec2::new(780.0, 320.0))
        .show(ctx, |ui| {
            let pal = UiPalette::from_visuals(ui.visuals());
            let cfg = session.annotations().measure_config.clone();
            let has_rows = !session.annotations().measure_results.rows.is_empty();
            let sel = session.annotations().measure_results.selected_row;

            ui.horizontal_wrapped(|ui| {
                if tip_button_enabled(
                    ui,
                    has_rows,
                    "Copy",
                    "Copy results table as tab-separated values",
                )
                .clicked()
                {
                    let (headers, table_rows) =
                        session.annotations().measure_results.to_export_table(&cfg);
                    let tsv = m4d_annotations::format_table_tsv(&headers, &table_rows);
                    ui.ctx().copy_text(tsv);
                }
                if tip_button_enabled(
                    ui,
                    has_rows,
                    "Export CSV...",
                    "Export results table to a CSV file",
                )
                .clicked()
                {
                    action = Some(RoiResultsAction::ExportCsv);
                }
                if tip_button_enabled(
                    ui,
                    has_rows,
                    "Summarize",
                    "Append summary statistics rows to the table",
                )
                .clicked()
                {
                    let summary = session.annotations().measure_results.summarize();
                    session.annotations_mut().measure_results.push_rows(summary);
                }
                if tip_button_enabled(
                    ui,
                    has_rows,
                    "Plot over T",
                    "Plot measured values across timepoints",
                )
                .clicked()
                {
                    action = Some(RoiResultsAction::PlotOverT);
                }
                if tip_button_enabled(
                    ui,
                    sel.is_some(),
                    "Delete row",
                    "Delete the selected result row",
                )
                .clicked()
                    && let Some(idx) = sel
                {
                    session.annotations_mut().measure_results.remove_row(idx);
                }
                if tip_button_enabled(ui, has_rows, "Clear", "Clear all measurement rows").clicked()
                {
                    session.annotations_mut().measure_results.clear();
                }
                if tip_button(
                    ui,
                    "Set Measurements...",
                    "Choose which measurement columns to compute",
                )
                .clicked()
                {
                    action = Some(RoiResultsAction::OpenSetMeasurements);
                }
                if session.annotations().is_measure_running() {
                    ui.spinner();
                }
            });

            ui.add_space(4.0);

            let data_headers = MeasureResultsTable::headers(&cfg);
            let mut all_headers: Vec<&'static str> = Vec::with_capacity(data_headers.len() + 1);
            all_headers.push("#");
            all_headers.extend_from_slice(&data_headers);

            let header_font = FontId::new(11.5, semibold_family());
            let cell_text_font = FontId::proportional(11.5);
            let cell_num_font = FontId::monospace(11.5);
            let idx_font = FontId::monospace(11.0);

            let col_widths = compute_col_widths(
                ui.painter(),
                &all_headers,
                &session.annotations().measure_results,
                &cfg,
                &header_font,
                &cell_text_font,
                &cell_num_font,
                &idx_font,
            );
            let mut col_x = Vec::with_capacity(col_widths.len());
            let mut x_acc = 0.0f32;
            for &w in &col_widths {
                col_x.push(x_acc);
                x_acc += w;
            }
            let total_w = x_acc.max(ui.available_width());
            let rows_len = session.annotations().measure_results.rows.len();
            let mut jump: Option<(MeasureSourceRef, u32, usize)> = None;

            egui::ScrollArea::horizontal()
                .id_salt("results-hscroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.set_min_width(total_w);

                    let (hdr_rect, _) = allocate_hover_exact_size(ui, Vec2::new(total_w, HEADER_H));
                    let hp = ui.painter();
                    hp.rect_filled(hdr_rect, 0.0, pal.control);
                    hp.line_segment(
                        [
                            Pos2::new(hdr_rect.left(), hdr_rect.bottom() - 0.5),
                            Pos2::new(hdr_rect.right(), hdr_rect.bottom() - 0.5),
                        ],
                        Stroke::new(1.0, pal.border_strong),
                    );
                    let hdr_line_col = pal.border.gamma_multiply(0.55);
                    for (ci, &h) in all_headers.iter().enumerate() {
                        let x0 = hdr_rect.left() + col_x[ci];
                        let w = col_widths[ci];
                        if ci > 0 {
                            hp.line_segment(
                                [
                                    Pos2::new(x0, hdr_rect.top()),
                                    Pos2::new(x0, hdr_rect.bottom()),
                                ],
                                Stroke::new(1.0, hdr_line_col),
                            );
                        }
                        let cell_rect = Rect::from_min_max(
                            Pos2::new(x0 + CELL_PAD_X, hdr_rect.top()),
                            Pos2::new(
                                (x0 + w - CELL_PAD_X).max(x0 + CELL_PAD_X),
                                hdr_rect.bottom(),
                            ),
                        );
                        let (anchor, pos) = if is_left_aligned_col(ci) {
                            (
                                Align2::LEFT_CENTER,
                                Pos2::new(cell_rect.left(), cell_rect.center().y),
                            )
                        } else {
                            (
                                Align2::RIGHT_CENTER,
                                Pos2::new(cell_rect.right(), cell_rect.center().y),
                            )
                        };
                        hp.with_clip_rect(cell_rect.intersect(hdr_rect)).text(
                            pos,
                            anchor,
                            h,
                            header_font.clone(),
                            pal.text_primary,
                        );
                    }

                    egui::ScrollArea::vertical()
                        .id_salt("results-vscroll")
                        .auto_shrink([false, false])
                        .show_rows(ui, ROW_H, rows_len, |ui, range| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            if rows_len == 0 {
                                let (empty_rect, _) = allocate_hover_exact_size(
                                    ui,
                                    Vec2::new(total_w, ui.available_height().max(80.0)),
                                );
                                ui.painter().text(
                                    empty_rect.center(),
                                    Align2::CENTER_CENTER,
                                    "No measurements",
                                    cell_text_font.clone(),
                                    pal.text_muted,
                                );
                                return;
                            }
                            let table = &session.annotations().measure_results;
                            let row_line_col = pal.border.gamma_multiply(0.35);
                            for idx in range {
                                let Some(row) = table.rows.get(idx) else {
                                    continue;
                                };
                                let cells = MeasureResultsTable::format_row(row, &cfg);
                                let is_sel = table.selected_row == Some(idx);
                                let is_summary = row.channel_name == "Summary";
                                let idx_str = (idx + 1).to_string();
                                let row_label = format!("Result row {}", idx + 1);
                                let ((), resp) = tip_allocate_interactive(
                                    ui,
                                    Vec2::new(total_w, ROW_H),
                                    InteractiveSense::Click,
                                    "Click to select and jump to timepoint",
                                    |ui, row_rect, resp| {
                                        let bg = if is_sel && resp.hovered() {
                                            pal.highlight_hover
                                        } else if is_sel {
                                            pal.highlight
                                        } else if resp.hovered() {
                                            pal.control_hover
                                        } else if idx.is_multiple_of(2) {
                                            pal.background
                                        } else {
                                            pal.surface
                                        };
                                        let rp = ui.painter();
                                        rp.rect_filled(row_rect, 0.0, bg);
                                        if is_sel {
                                            let strip = Rect::from_min_max(
                                                row_rect.min,
                                                Pos2::new(row_rect.left() + 2.5, row_rect.bottom()),
                                            );
                                            rp.rect_filled(strip, 0.0, pal.indicator);
                                        }
                                        if is_summary {
                                            rp.line_segment(
                                                [
                                                    Pos2::new(
                                                        row_rect.left(),
                                                        row_rect.top() + 0.5,
                                                    ),
                                                    Pos2::new(
                                                        row_rect.right(),
                                                        row_rect.top() + 0.5,
                                                    ),
                                                ],
                                                Stroke::new(
                                                    1.0,
                                                    pal.border_strong.gamma_multiply(0.75),
                                                ),
                                            );
                                        }
                                        rp.line_segment(
                                            [
                                                Pos2::new(row_rect.left(), row_rect.bottom() - 0.5),
                                                Pos2::new(
                                                    row_rect.right(),
                                                    row_rect.bottom() - 0.5,
                                                ),
                                            ],
                                            Stroke::new(1.0, row_line_col),
                                        );

                                        for ci in 0..all_headers.len() {
                                            let x0 = row_rect.left() + col_x[ci];
                                            let w = col_widths[ci];
                                            if ci > 0 {
                                                rp.line_segment(
                                                    [
                                                        Pos2::new(x0, row_rect.top()),
                                                        Pos2::new(x0, row_rect.bottom()),
                                                    ],
                                                    Stroke::new(1.0, row_line_col),
                                                );
                                            }
                                            let text = if ci == 0 {
                                                idx_str.as_str()
                                            } else {
                                                cells.get(ci - 1).map(String::as_str).unwrap_or("")
                                            };
                                            if text.is_empty() {
                                                continue;
                                            }
                                            let cell_rect = Rect::from_min_max(
                                                Pos2::new(x0 + CELL_PAD_X, row_rect.top()),
                                                Pos2::new(
                                                    (x0 + w - CELL_PAD_X).max(x0 + CELL_PAD_X),
                                                    row_rect.bottom(),
                                                ),
                                            );
                                            let (anchor, pos, font, color) = if ci == 0 {
                                                (
                                                    Align2::RIGHT_CENTER,
                                                    Pos2::new(
                                                        cell_rect.right(),
                                                        cell_rect.center().y,
                                                    ),
                                                    idx_font.clone(),
                                                    pal.text_muted,
                                                )
                                            } else if is_left_aligned_col(ci) {
                                                (
                                                    Align2::LEFT_CENTER,
                                                    Pos2::new(
                                                        cell_rect.left(),
                                                        cell_rect.center().y,
                                                    ),
                                                    cell_text_font.clone(),
                                                    if is_summary {
                                                        pal.text_secondary
                                                    } else {
                                                        pal.text_primary
                                                    },
                                                )
                                            } else {
                                                (
                                                    Align2::RIGHT_CENTER,
                                                    Pos2::new(
                                                        cell_rect.right(),
                                                        cell_rect.center().y,
                                                    ),
                                                    cell_num_font.clone(),
                                                    pal.text_primary,
                                                )
                                            };
                                            rp.with_clip_rect(cell_rect.intersect(row_rect))
                                                .text(pos, anchor, text, font, color);
                                        }
                                        (
                                            (),
                                            egui::WidgetInfo::labeled(
                                                egui::Role::Button,
                                                true,
                                                &row_label,
                                            ),
                                        )
                                    },
                                );
                                if resp.clicked() {
                                    jump = Some((row.source.clone(), row.timepoint, idx));
                                }
                            }
                        });
                });

            if let Some((src, t, idx)) = jump {
                session.annotations_mut().measure_results.selected_row = Some(idx);
                session.playback_mut().pause();
                session.dispatch(ViewerCommand::SetTimepoint(t));
                match src {
                    MeasureSourceRef::SavedRoi(id) => {
                        if session
                            .annotations()
                            .roi_records()
                            .iter()
                            .any(|r| r.id == id)
                        {
                            session.select_saved_roi(id, false);
                        }
                    }
                    MeasureSourceRef::SegLabel {
                        channel_id,
                        label_id,
                    } => {
                        session.annotations_mut().active_seg_channel = Some(channel_id);
                        session.annotations_mut().active_label_id = label_id;
                    }
                    MeasureSourceRef::ActiveRoi => {}
                }
            }
        });

    *open = is_open;
    action
}

fn is_left_aligned_col(ci: usize) -> bool {
    ci == 1 || ci == 2
}

fn col_bounds(ci: usize) -> (f32, f32) {
    match ci {
        0 => (36.0, 72.0),
        1 => (96.0, 220.0),
        2 => (64.0, 140.0),
        3 => (42.0, 72.0),
        _ => (72.0, 160.0),
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_col_widths(
    painter: &egui::Painter,
    all_headers: &[&'static str],
    table: &MeasureResultsTable,
    cfg: &MeasureConfig,
    header_font: &FontId,
    cell_text_font: &FontId,
    cell_num_font: &FontId,
    idx_font: &FontId,
) -> Vec<f32> {
    let mut widths: Vec<f32> = all_headers
        .iter()
        .enumerate()
        .map(|(ci, h)| {
            let (min_w, max_w) = col_bounds(ci);
            let hw = painter
                .layout_no_wrap((*h).to_string(), header_font.clone(), egui::Color32::WHITE)
                .size()
                .x;
            (hw + 2.0 * CELL_PAD_X).clamp(min_w, max_w)
        })
        .collect();

    let n = table.rows.len();
    let sample_head = n.min(256);
    let tail_start = n.saturating_sub(64).max(sample_head);
    let sample_indices = (0..sample_head).chain(tail_start..n);
    for idx in sample_indices {
        let Some(row) = table.rows.get(idx) else {
            continue;
        };
        let idx_str = (idx + 1).to_string();
        let idx_w = painter
            .layout_no_wrap(idx_str, idx_font.clone(), egui::Color32::WHITE)
            .size()
            .x
            + 2.0 * CELL_PAD_X;
        let (min0, max0) = col_bounds(0);
        widths[0] = widths[0].max(idx_w).clamp(min0, max0);

        let cells = MeasureResultsTable::format_row(row, cfg);
        for (i, cell) in cells.iter().enumerate() {
            let ci = i + 1;
            if ci >= widths.len() || cell.is_empty() {
                continue;
            }
            let (min_w, max_w) = col_bounds(ci);
            let font = if is_left_aligned_col(ci) {
                cell_text_font.clone()
            } else {
                cell_num_font.clone()
            };
            let cw = painter
                .layout_no_wrap(cell.clone(), font, egui::Color32::WHITE)
                .size()
                .x
                + 2.0 * CELL_PAD_X;
            widths[ci] = widths[ci].max(cw).clamp(min_w, max_w);
        }
    }
    widths
}
