use crate::readouts_bar::{ReadoutFonts, paint_fixed_slot};
use crate::theme::UiPalette;
use crate::tooltips::{InteractiveSense, tip_allocate_interactive, tip_button_min_size};
use crate::viewer_bar::{measure_text_width, truncate_to_width};
use egui::{Align2, CornerRadius, RichText, Stroke, StrokeKind, Vec2};
use m4d_viewer::{
    ActiveTool, FrameReport, RoiToolKind, SegToolKind, TrackToolKind, ViewerCommand, ViewerSession,
};

const MSG_GAP: f32 = 8.0;

pub(crate) struct TransientReadouts {
    focus_active: bool,
    exit_focus_w: f32,
    failed_badge: Option<(String, f32, f32)>,
    tool_pill: Option<(&'static str, f32)>,
    loading_badge: Option<(String, f32)>,
    cpu_fallback_w: f32,
    pub(crate) required_interactive_w: f32,
    pub(crate) has_any: bool,
}

pub(crate) fn build_transient_readouts(
    painter: &egui::Painter,
    session: &ViewerSession,
    report: &FrameReport,
    is_cpu_fallback: bool,
    fonts: &ReadoutFonts,
) -> TransientReadouts {
    let focus_active = report.focus_active;
    let exit_focus_w = (measure_text_width(painter, "Exit Focus", &fonts.label) + 16.0)
        .ceil()
        .max(64.0);
    let failed_n = report.residency.failed_bricks;
    let failed_badge = (failed_n > 0).then(|| {
        let text = if failed_n == 1 {
            "1 failed brick".to_string()
        } else {
            format!("{failed_n} failed bricks")
        };
        let text_w = measure_text_width(painter, &text, &fonts.val).ceil() + 1.0;
        let retry_w = (measure_text_width(painter, "Retry", &fonts.label) + 16.0)
            .ceil()
            .max(44.0);
        (text, text_w, retry_w)
    });
    let tool_pill = active_tool_label(session.state().active_tool).map(|lbl| {
        let pill_w = (measure_text_width(painter, lbl, &fonts.bold) + 16.0).ceil();
        (lbl, pill_w)
    });
    let loading_badge = (report.active_brick_count > 0
        && report.ready_brick_count < report.active_brick_count)
        .then(|| {
            let text = format!(
                "Loading {}/{}",
                report.ready_brick_count, report.active_brick_count
            );
            let text_w = measure_text_width(painter, &text, &fonts.val).ceil() + 1.0;
            (text, text_w)
        });
    let cpu_fallback_w = if is_cpu_fallback {
        measure_text_width(painter, "CPU fallback", &fonts.val).ceil() + 1.0
    } else {
        0.0
    };

    let mut required_interactive_w = 0.0f32;
    let mut add_req = |w: f32| {
        if required_interactive_w > 0.0 {
            required_interactive_w += MSG_GAP;
        }
        required_interactive_w += w;
    };
    if focus_active {
        add_req(exit_focus_w);
    }
    if let Some((_, text_w, retry_w)) = &failed_badge {
        add_req(*text_w + 4.0 + *retry_w);
    }
    if let Some((_, pill_w)) = tool_pill {
        add_req(pill_w);
    }
    let has_any = required_interactive_w > 0.0 || loading_badge.is_some() || cpu_fallback_w > 0.0;

    TransientReadouts {
        focus_active,
        exit_focus_w,
        failed_badge,
        tool_pill,
        loading_badge,
        cpu_fallback_w,
        required_interactive_w,
        has_any,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_transient_readouts_aligned(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    tr: &TransientReadouts,
    hovered_label: Option<&str>,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
    avail_w: Option<f32>,
) {
    let mut used_w = tr.required_interactive_w;
    let mut has_item = used_w > 0.0;

    let label_fit: Option<(String, f32)> = hovered_label.and_then(|lbl| {
        let gap = if has_item { MSG_GAP } else { 0.0 };
        match avail_w {
            Some(lim) => {
                let rem = lim - used_w - gap;
                if rem >= 16.0 {
                    let (disp, _) = truncate_to_width(ui.painter(), lbl, &fonts.val, rem);
                    let w =
                        (measure_text_width(ui.painter(), &disp, &fonts.val).ceil() + 1.0).min(rem);
                    used_w += gap + w;
                    has_item = true;
                    Some((disp, w))
                } else {
                    None
                }
            }
            None => {
                let w = measure_text_width(ui.painter(), lbl, &fonts.val).ceil() + 1.0;
                used_w += gap + w;
                has_item = true;
                Some((lbl.to_string(), w))
            }
        }
    });

    let show_loading = tr.loading_badge.as_ref().is_some_and(|(_, text_w)| {
        let gap = if has_item { MSG_GAP } else { 0.0 };
        let fits = avail_w.is_none_or(|lim| used_w + gap + *text_w <= lim + 0.5);
        if fits {
            used_w += gap + *text_w;
            has_item = true;
        }
        fits
    });

    let show_cpu = if tr.cpu_fallback_w > 0.0 {
        let gap = if has_item { MSG_GAP } else { 0.0 };
        let fits = avail_w.is_none_or(|lim| used_w + gap + tr.cpu_fallback_w <= lim + 0.5);
        if fits {
            used_w += gap + tr.cpu_fallback_w;
        }
        fits
    } else {
        false
    };

    if let Some(lim) = avail_w {
        let pad_left = (lim - used_w).max(0.0);
        if pad_left > 0.0 {
            ui.add_space(pad_left);
        }
    }

    let mut first = true;
    let emit_gap = |ui: &mut egui::Ui, first: &mut bool| {
        if !*first {
            ui.add_space(MSG_GAP);
        }
        *first = false;
    };

    if tr.focus_active {
        emit_gap(ui, &mut first);
        if tip_button_min_size(
            ui,
            RichText::new("Exit Focus").size(11.5),
            Vec2::new(tr.exit_focus_w, 22.0),
            "Exit Focus View and restore full volume",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::SetFocusRoiActive(false));
        }
    }

    if let Some((ref ft, text_w, retry_w)) = tr.failed_badge {
        emit_gap(ui, &mut first);
        let err_tip = session.last_decode_error().unwrap_or("Brick decode failed");
        paint_fixed_slot(
            ui,
            text_w,
            row_h,
            ft,
            &fonts.val,
            pal.error,
            Align2::LEFT_CENTER,
            err_tip,
        );
        ui.add_space(4.0);
        if tip_button_min_size(
            ui,
            RichText::new("Retry").size(11.5),
            Vec2::new(retry_w, 22.0),
            "Retry failed brick reads",
        )
        .clicked()
        {
            session.retry_failed_bricks();
        }
    }

    if let Some((lbl, pill_w)) = tr.tool_pill {
        emit_gap(ui, &mut first);
        let ((), presp) = tip_allocate_interactive(
            ui,
            Vec2::new(pill_w, 20.0),
            InteractiveSense::Click,
            "Click to return to Hand tool",
            |ui, pr, presp| {
                let bg = if presp.hovered() {
                    pal.highlight_hover
                } else {
                    pal.highlight
                };
                let border_col = if presp.hovered() {
                    pal.text_primary
                } else {
                    pal.indicator
                };
                ui.painter().rect(
                    pr,
                    CornerRadius::same(10),
                    bg,
                    Stroke::new(1.0, border_col),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    pr.center(),
                    Align2::CENTER_CENTER,
                    lbl,
                    fonts.bold.clone(),
                    pal.text_primary,
                );
                (
                    (),
                    egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), lbl),
                )
            },
        );
        if presp.clicked() {
            session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
        }
    }

    if show_loading && let Some((ref lt, text_w)) = tr.loading_badge {
        emit_gap(ui, &mut first);
        paint_fixed_slot(
            ui,
            text_w,
            row_h,
            lt,
            &fonts.val,
            pal.warn,
            Align2::LEFT_CENTER,
            "Bricks loaded into GPU atlas",
        );
    }

    if show_cpu {
        emit_gap(ui, &mut first);
        paint_fixed_slot(
            ui,
            tr.cpu_fallback_w,
            row_h,
            "CPU fallback",
            &fonts.val,
            pal.warn,
            Align2::LEFT_CENTER,
            "Rendering on software adapter",
        );
    }

    if let Some((disp, w)) = label_fit {
        emit_gap(ui, &mut first);
        paint_fixed_slot(
            ui,
            w,
            row_h,
            &disp,
            &fonts.val,
            pal.indicator,
            Align2::LEFT_CENTER,
            "Segmentation label under pointer",
        );
    }
}

fn active_tool_label(tool: ActiveTool) -> Option<&'static str> {
    match tool {
        ActiveTool::Hand => None,
        ActiveTool::Seg(SegToolKind::PaintBrush) => Some("Paint"),
        ActiveTool::Seg(SegToolKind::PaintFill) => Some("Fill"),
        ActiveTool::Seg(SegToolKind::ExpandShrink) => Some("Morph"),
        ActiveTool::Seg(SegToolKind::EraseBrush) => Some("Erase"),
        ActiveTool::Seg(SegToolKind::EraseFill) => Some("Erase Fill"),
        ActiveTool::Seg(SegToolKind::PickLabel) => Some("Pick Label"),
        ActiveTool::Track(TrackToolKind::Place) => Some("Track Place"),
        ActiveTool::Track(TrackToolKind::Edit) => Some("Track Edit"),
        ActiveTool::Track(TrackToolKind::Erase) => Some("Track Erase"),
        ActiveTool::Roi(RoiToolKind::Line) => Some("Line"),
        ActiveTool::Roi(RoiToolKind::Box) => Some("Box"),
        ActiveTool::Roi(RoiToolKind::Ellipsoid) => Some("Ellipse"),
        ActiveTool::FocusBox => Some("Focus Box"),
    }
}
