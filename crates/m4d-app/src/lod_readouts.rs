use crate::readouts_bar::{ReadoutFonts, paint_fixed_slot};
use crate::theme::UiPalette;
use crate::viewer_bar::measure_text_width;
use egui::{Align2, Color32, CornerRadius, RichText, Sense, Stroke, StrokeKind, Vec2};
use m4d_viewer::{
    ActiveTool, FrameReport, PanelKind, RoiToolKind, SegToolKind, TrackToolKind, ViewerCommand,
    ViewerSession,
};

struct LodSlotSpec<'a> {
    value: String,
    slot_w: f32,
    val_color: Color32,
    tooltip: &'a str,
}

pub(crate) struct LodSummary<'a> {
    show_slices: bool,
    show_3d: bool,
    show_seg: bool,
    slices_head_w: f32,
    vol_head_w: f32,
    seg_head_w: f32,
    slash_w: f32,
    slices_group_w: f32,
    vol_group_w: f32,
    slice_slots: Vec<LodSlotSpec<'a>>,
    vol_slots: Vec<LodSlotSpec<'a>>,
    seg_slot: Option<LodSlotSpec<'a>>,
    pub(crate) lod_reserved_w: f32,
}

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

pub(crate) fn build_lod_summary<'a>(
    painter: &egui::Painter,
    session: &ViewerSession,
    report: &FrameReport,
    any_visible: bool,
    fonts: &ReadoutFonts,
    pal: &UiPalette,
) -> LodSummary<'a> {
    let layout = session.state().layout;
    let show_3d = layout.shows(PanelKind::Volume3D);
    let vis_slice_lods: Vec<u32> = [PanelKind::Xy, PanelKind::Xz, PanelKind::Yz]
        .into_iter()
        .filter(|&k| layout.shows(k))
        .map(|k| report.slice_lods[k.index()])
        .collect();
    let show_slices = !vis_slice_lods.is_empty();
    let slice_shown = if !report.has_published || vis_slice_lods.is_empty() {
        "—".to_string()
    } else if vis_slice_lods.iter().all(|&l| l == vis_slice_lods[0]) {
        format!("L{}", vis_slice_lods[0])
    } else {
        "Mx".to_string()
    };
    let vol_shown = report.has_published.then_some(report.volume_lod);
    let show_seg = !session.annotations().seg_channels().is_empty()
        || report.seg_label_lods.is_some()
        || report.seg_updating;
    let seg_shown_text = match report.seg_label_lods {
        Some((Some(l2), Some(l3))) if l2 == l3 => format!("L{l2}"),
        Some((Some(l2), Some(l3))) => format!("L{l2}/L{l3}"),
        Some((Some(l2), None)) => format!("L{l2}"),
        Some((None, Some(l3))) => format!("L{l3}"),
        _ => "—".to_string(),
    };

    let levels_gt_10 = session.manifest().levels.len() > 10;
    let lod_reserve = if levels_gt_10 { "L99" } else { "L9" };
    let lod_slot_w = measure_text_width(painter, lod_reserve, &fonts.val)
        .max(measure_text_width(painter, "Mx", &fonts.val))
        .max(measure_text_width(painter, "—", &fonts.val))
        .max(17.0)
        .ceil()
        + 1.0;
    let seg_reserve = if levels_gt_10 { "L99/L99" } else { "L9/L9" };
    let seg_slot_w = measure_text_width(painter, seg_reserve, &fonts.val)
        .max(measure_text_width(painter, &seg_shown_text, &fonts.val))
        .max(measure_text_width(painter, "—", &fonts.val))
        .ceil()
        + 1.0;
    let slash_w = measure_text_width(painter, "/", &fonts.label).ceil() + 4.0;

    let slices_head_w = measure_text_width(painter, "Slices", &fonts.bold).ceil() + 1.0;
    let vol_head_w = measure_text_width(painter, "3D", &fonts.bold).ceil() + 1.0;
    let seg_head_w = measure_text_width(painter, "Seg", &fonts.bold).ceil() + 1.0;

    let slice_slots = build_slice_slots(report, any_visible, &slice_shown, lod_slot_w, pal);
    let vol_slots = build_volume_slots(report, any_visible, vol_shown, lod_slot_w, pal);
    let seg_slot = show_seg.then(|| LodSlotSpec {
        value: seg_shown_text,
        slot_w: seg_slot_w,
        val_color: if report.seg_updating {
            pal.warn
        } else if report.seg_label_lods.is_some() {
            pal.text_primary
        } else {
            pal.text_muted
        },
        tooltip: if report.seg_updating {
            "Segmentation detail (updating...)"
        } else {
            "Segmentation detail currently shown"
        },
    });

    let slices_group_w = slices_head_w + 4.0 + lod_slot_w + slash_w + lod_slot_w;
    let vol_group_w = vol_head_w + 4.0 + lod_slot_w + slash_w + lod_slot_w + slash_w + lod_slot_w;
    let seg_group_w = seg_head_w + 4.0 + seg_slot_w;
    let mut lod_reserved_w = slices_group_w + 8.0 + vol_group_w;
    if show_seg {
        lod_reserved_w += 8.0 + seg_group_w;
    }

    LodSummary {
        show_slices,
        show_3d,
        show_seg,
        slices_head_w,
        vol_head_w,
        seg_head_w,
        slash_w,
        slices_group_w,
        vol_group_w,
        slice_slots,
        vol_slots,
        seg_slot,
        lod_reserved_w,
    }
}

pub(crate) fn draw_stable_lod_readouts(
    ui: &mut egui::Ui,
    lods: &LodSummary<'_>,
    report: &FrameReport,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
) {
    if lods.show_slices {
        draw_lod_group(
            ui,
            row_h,
            "Slices",
            lods.slices_head_w,
            pal.text_secondary,
            "2D slice detail level",
            &lods.slice_slots,
            lods.slash_w,
            fonts,
            pal.text_muted,
        );
    } else {
        ui.allocate_exact_size(Vec2::new(lods.slices_group_w, row_h), Sense::hover());
    }

    ui.add_space(8.0);

    if lods.show_3d {
        let (col, tip) = if report.focus_active {
            (pal.indicator, "Focus View active — 3D volume detail")
        } else {
            (pal.text_secondary, "3D volume detail level")
        };
        draw_lod_group(
            ui,
            row_h,
            "3D",
            lods.vol_head_w,
            col,
            tip,
            &lods.vol_slots,
            lods.slash_w,
            fonts,
            pal.text_muted,
        );
    } else {
        ui.allocate_exact_size(Vec2::new(lods.vol_group_w, row_h), Sense::hover());
    }

    if lods.show_seg
        && let Some(ref slot) = lods.seg_slot
    {
        ui.add_space(8.0);
        let (head_col, head_tip) = if report.seg_updating {
            (pal.warn, "Segmentation detail (updating...)")
        } else {
            (pal.text_secondary, "Segmentation label detail level")
        };
        paint_fixed_slot(
            ui,
            lods.seg_head_w,
            row_h,
            "Seg",
            &fonts.bold,
            head_col,
            Align2::LEFT_CENTER,
            head_tip,
        );
        ui.add_space(4.0);
        paint_fixed_slot(
            ui,
            slot.slot_w,
            row_h,
            &slot.value,
            &fonts.val,
            slot.val_color,
            Align2::CENTER_CENTER,
            slot.tooltip,
        );
    }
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
            required_interactive_w += 8.0;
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
pub(crate) fn draw_transient_readouts(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    tr: &TransientReadouts,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
    max_right_x: Option<f32>,
) -> f32 {
    let mut cur_x = ui.cursor().left();
    let mut first = true;

    let emit_gap = |ui: &mut egui::Ui, cur_x: &mut f32, first: &mut bool| {
        if !*first {
            ui.add_space(8.0);
            *cur_x += 8.0;
        }
        *first = false;
    };

    if tr.focus_active {
        emit_gap(ui, &mut cur_x, &mut first);
        if ui
            .add(
                egui::Button::new(RichText::new("Exit Focus").size(11.5))
                    .min_size(Vec2::new(tr.exit_focus_w, 22.0)),
            )
            .on_hover_text("Exit Focus View and restore full volume")
            .clicked()
        {
            session.dispatch(ViewerCommand::SetFocusRoiActive(false));
        }
        cur_x += tr.exit_focus_w;
    }

    if let Some((ref ft, text_w, retry_w)) = tr.failed_badge {
        emit_gap(ui, &mut cur_x, &mut first);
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
        if ui
            .add(
                egui::Button::new(RichText::new("Retry").size(11.5))
                    .min_size(Vec2::new(retry_w, 22.0)),
            )
            .on_hover_text("Retry failed brick reads")
            .clicked()
        {
            session.retry_failed_bricks();
        }
        cur_x += text_w + 4.0 + retry_w;
    }

    if let Some((lbl, pill_w)) = tr.tool_pill {
        emit_gap(ui, &mut cur_x, &mut first);
        let (pr, presp) = ui.allocate_exact_size(Vec2::new(pill_w, 20.0), Sense::click());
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
        if presp.on_hover_text("Click to return to Hand").clicked() {
            session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
        }
        cur_x += pill_w;
    }

    if let Some((ref lt, text_w)) = tr.loading_badge {
        let gap = if first { 0.0 } else { 8.0 };
        let fits = max_right_x.is_none_or(|lim| cur_x + gap + text_w <= lim + 0.5);
        if fits {
            emit_gap(ui, &mut cur_x, &mut first);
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
            cur_x += text_w;
        }
    }

    if tr.cpu_fallback_w > 0.0 {
        let gap = if first { 0.0 } else { 8.0 };
        let fits = max_right_x.is_none_or(|lim| cur_x + gap + tr.cpu_fallback_w <= lim + 0.5);
        if fits {
            emit_gap(ui, &mut cur_x, &mut first);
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
            cur_x += tr.cpu_fallback_w;
        }
    }

    cur_x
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

fn build_slice_slots<'a>(
    report: &FrameReport,
    any_visible: bool,
    slice_shown: &str,
    slot_w: f32,
    pal: &UiPalette,
) -> Vec<LodSlotSpec<'a>> {
    if !any_visible {
        return vec![
            LodSlotSpec {
                value: "—".to_string(),
                slot_w,
                val_color: pal.text_muted,
                tooltip: "No visible channels",
            },
            LodSlotSpec {
                value: "—".to_string(),
                slot_w,
                val_color: pal.text_muted,
                tooltip: "No visible channels",
            },
        ];
    }
    if report.is_playing {
        vec![
            LodSlotSpec {
                value: fmt_opt_lod(report.planned_slice_lod),
                slot_w,
                val_color: pal.text_primary,
                tooltip: "Play: detail used during playback",
            },
            LodSlotSpec {
                value: slice_shown.to_string(),
                slot_w,
                val_color: pal.text_primary,
                tooltip: "Shown: detail currently displayed",
            },
        ]
    } else {
        vec![
            LodSlotSpec {
                value: fmt_opt_lod(report.ideal_slice_lod),
                slot_w,
                val_color: pal.text_secondary,
                tooltip: "Ideal: detail suited to this view",
            },
            LodSlotSpec {
                value: slice_shown.to_string(),
                slot_w,
                val_color: pal.text_primary,
                tooltip: "Shown: detail currently displayed",
            },
        ]
    }
}

fn build_volume_slots<'a>(
    report: &FrameReport,
    any_visible: bool,
    vol_shown: Option<u32>,
    slot_w: f32,
    pal: &UiPalette,
) -> Vec<LodSlotSpec<'a>> {
    let val_col = if report.focus_active {
        pal.indicator
    } else {
        pal.text_primary
    };
    if !any_visible {
        return vec![
            LodSlotSpec {
                value: "—".to_string(),
                slot_w,
                val_color: pal.text_muted,
                tooltip: "No visible channels",
            },
            LodSlotSpec {
                value: "—".to_string(),
                slot_w,
                val_color: pal.text_muted,
                tooltip: "No visible channels",
            },
            LodSlotSpec {
                value: "—".to_string(),
                slot_w,
                val_color: pal.text_muted,
                tooltip: "No visible channels",
            },
        ];
    }
    if report.is_playing {
        vec![
            LodSlotSpec {
                value: fmt_opt_lod(report.planned_volume_lod),
                slot_w,
                val_color: val_col,
                tooltip: "Play: detail used during playback",
            },
            LodSlotSpec {
                value: "—".to_string(),
                slot_w,
                val_color: pal.text_muted,
                tooltip: "Resident: background warming pauses during playback",
            },
            LodSlotSpec {
                value: fmt_opt_lod(vol_shown),
                slot_w,
                val_color: val_col,
                tooltip: "Shown: detail currently displayed",
            },
        ]
    } else {
        vec![
            LodSlotSpec {
                value: fmt_opt_lod(report.ideal_volume_lod),
                slot_w,
                val_color: pal.text_secondary,
                tooltip: "Ideal: detail suited to this view",
            },
            LodSlotSpec {
                value: fmt_opt_lod(report.resident_volume_lod),
                slot_w,
                val_color: pal.text_secondary,
                tooltip: "Resident: detail available in GPU memory",
            },
            LodSlotSpec {
                value: fmt_opt_lod(vol_shown),
                slot_w,
                val_color: val_col,
                tooltip: "Shown: detail currently displayed",
            },
        ]
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_lod_group(
    ui: &mut egui::Ui,
    row_h: f32,
    heading: &str,
    heading_w: f32,
    heading_color: Color32,
    heading_tip: &str,
    slots: &[LodSlotSpec<'_>],
    slash_w: f32,
    fonts: &ReadoutFonts,
    slash_color: Color32,
) {
    paint_fixed_slot(
        ui,
        heading_w,
        row_h,
        heading,
        &fonts.bold,
        heading_color,
        Align2::LEFT_CENTER,
        heading_tip,
    );
    ui.add_space(4.0);
    for (i, slot) in slots.iter().enumerate() {
        if i > 0 {
            paint_fixed_slot(
                ui,
                slash_w,
                row_h,
                "/",
                &fonts.label,
                slash_color,
                Align2::CENTER_CENTER,
                "",
            );
        }
        paint_fixed_slot(
            ui,
            slot.slot_w,
            row_h,
            &slot.value,
            &fonts.val,
            slot.val_color,
            Align2::CENTER_CENTER,
            slot.tooltip,
        );
    }
}

fn fmt_opt_lod(lod: Option<u32>) -> String {
    match lod {
        Some(l) => format!("L{l}"),
        None => "—".to_string(),
    }
}
