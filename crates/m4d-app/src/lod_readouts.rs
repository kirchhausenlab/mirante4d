use crate::readouts_bar::{ReadoutFonts, paint_fixed_slot};
use crate::theme::UiPalette;
use crate::viewer_bar::measure_text_width;
use egui::{Align2, Color32, RichText, Vec2};
use m4d_viewer::{FrameReport, PanelKind, ViewerCommand, ViewerSession};

struct LodMetricSpec<'a> {
    label: &'a str,
    label_w: f32,
    value: String,
    slot_w: f32,
    val_color: Color32,
    tooltip: &'a str,
}

impl<'a> LodMetricSpec<'a> {
    fn new(
        label: &'a str,
        label_w: f32,
        value: String,
        slot_w: f32,
        val_color: Color32,
        tooltip: &'a str,
    ) -> Self {
        Self {
            label,
            label_w,
            value,
            slot_w,
            val_color,
            tooltip,
        }
    }
}

pub(crate) struct LodSummary<'a> {
    show_slices: bool,
    show_3d: bool,
    show_seg: bool,
    slices_head_w: f32,
    vol_head: &'static str,
    vol_head_w: f32,
    seg_head_w: f32,
    seg_updating_w: f32,
    slice_metrics: Vec<LodMetricSpec<'a>>,
    vol_metrics: Vec<LodMetricSpec<'a>>,
    seg_metrics: Vec<LodMetricSpec<'a>>,
    cpu_fallback_w: f32,
    failed_badge: Option<(String, f32, f32)>,
    loading_badge: Option<(String, f32)>,
    exit_focus_w: f32,
    pub(crate) transient_w: f32,
    pub(crate) stable_right_w: f32,
}

pub(crate) fn build_lod_summary<'a>(
    painter: &egui::Painter,
    session: &ViewerSession,
    report: &FrameReport,
    any_visible: bool,
    is_cpu_fallback: bool,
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
    let show_seg = report.seg_label_lods.is_some() || report.seg_updating;
    let seg_shown_text = match report.seg_label_lods {
        Some((Some(l2), Some(l3))) if l2 == l3 => format!("L{l2}"),
        Some((Some(l2), Some(l3))) => format!("L{l2}/L{l3}"),
        Some((Some(l2), None)) => format!("L{l2}"),
        Some((None, Some(l3))) => format!("L{l3}"),
        _ => "—".to_string(),
    };

    let lod_reserve = if session.manifest().levels.len() > 10 {
        "L99"
    } else {
        "L9"
    };
    let lod_slot_w = measure_text_width(painter, lod_reserve, &fonts.val)
        .max(measure_text_width(painter, "Mx", &fonts.val))
        .max(17.0)
        .ceil()
        + 1.0;
    let seg_slot_w = measure_text_width(painter, "L9/L9", &fonts.val)
        .max(measure_text_width(painter, &seg_shown_text, &fonts.val))
        .ceil()
        + 1.0;

    let first_label_w = measure_text_width(painter, "Ideal", &fonts.label)
        .max(measure_text_width(painter, "Play", &fonts.label))
        .ceil()
        + 1.0;
    let resident_label_w = measure_text_width(painter, "Resident", &fonts.label).ceil() + 1.0;
    let shown_label_w = measure_text_width(painter, "Shown", &fonts.label).ceil() + 1.0;
    let lod_label_w = measure_text_width(painter, "LOD", &fonts.label).ceil() + 1.0;

    let cpu_fallback_w = if is_cpu_fallback {
        measure_text_width(painter, "CPU fallback", &fonts.val).ceil() + 1.0
    } else {
        0.0
    };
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
    let exit_focus_w = (measure_text_width(painter, "Exit Focus", &fonts.label) + 16.0)
        .ceil()
        .max(64.0);

    let slice_metrics = if show_slices {
        build_slice_metrics(
            report,
            any_visible,
            &slice_shown,
            first_label_w,
            shown_label_w,
            lod_label_w,
            lod_slot_w,
            pal,
        )
    } else {
        Vec::new()
    };
    let vol_metrics = if show_3d {
        build_volume_metrics(
            report,
            any_visible,
            vol_shown,
            first_label_w,
            resident_label_w,
            shown_label_w,
            lod_label_w,
            lod_slot_w,
            pal,
        )
    } else {
        Vec::new()
    };
    let seg_metrics = if show_seg {
        vec![LodMetricSpec::new(
            "Shown",
            shown_label_w,
            seg_shown_text,
            seg_slot_w,
            pal.text_primary,
            "Segmentation detail currently shown",
        )]
    } else {
        Vec::new()
    };

    let slices_head_w = measure_text_width(painter, "Slices", &fonts.bold).ceil() + 1.0;
    let vol_head = if report.focus_active {
        "Focus 3D"
    } else {
        "3D"
    };
    let vol_head_w = measure_text_width(painter, vol_head, &fonts.bold).ceil() + 1.0;
    let seg_head_w = measure_text_width(painter, "Seg", &fonts.bold).ceil() + 1.0;
    let seg_updating_w = measure_text_width(painter, "Updating", &fonts.label).ceil() + 1.0;

    let mut transient_w = 0.0f32;
    let mut add_transient = |w: f32| {
        if transient_w > 0.0 {
            transient_w += 8.0;
        }
        transient_w += w;
    };
    if cpu_fallback_w > 0.0 {
        add_transient(cpu_fallback_w);
    }
    if let Some((_, text_w, retry_w)) = &failed_badge {
        add_transient(*text_w + 4.0 + *retry_w);
    }
    if let Some((_, text_w)) = &loading_badge {
        add_transient(*text_w);
    }

    let mut stable_right_w = 0.0f32;
    let mut add_stable = |w: f32| {
        if stable_right_w > 0.0 {
            stable_right_w += 8.0;
        }
        stable_right_w += w;
    };
    if report.focus_active {
        add_stable(exit_focus_w);
    }
    if show_slices {
        add_stable(measure_lod_group(slices_head_w, &slice_metrics));
    }
    if show_3d {
        add_stable(measure_lod_group(vol_head_w, &vol_metrics));
    }
    if show_seg {
        let mut gw = measure_lod_group(seg_head_w, &seg_metrics);
        if report.seg_updating {
            gw += 4.0 + seg_updating_w;
        }
        add_stable(gw);
    }

    LodSummary {
        show_slices,
        show_3d,
        show_seg,
        slices_head_w,
        vol_head,
        vol_head_w,
        seg_head_w,
        seg_updating_w,
        slice_metrics,
        vol_metrics,
        seg_metrics,
        cpu_fallback_w,
        failed_badge,
        loading_badge,
        exit_focus_w,
        transient_w,
        stable_right_w,
    }
}

pub(crate) fn draw_transient_readouts(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    lods: &LodSummary<'_>,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
) {
    let mut first = true;
    let sep = |ui: &mut egui::Ui, first: &mut bool| {
        if !*first {
            ui.add_space(8.0);
        }
        *first = false;
    };

    if lods.cpu_fallback_w > 0.0 {
        sep(ui, &mut first);
        paint_fixed_slot(
            ui,
            lods.cpu_fallback_w,
            row_h,
            "CPU fallback",
            &fonts.val,
            pal.warn,
            Align2::LEFT_CENTER,
            "Rendering on software adapter",
        );
    }
    if let Some((ref ft, text_w, retry_w)) = lods.failed_badge {
        sep(ui, &mut first);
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
    }
    if let Some((ref lt, text_w)) = lods.loading_badge {
        sep(ui, &mut first);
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
}

pub(crate) fn draw_stable_lod_readouts(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    lods: &LodSummary<'_>,
    report: &FrameReport,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
) {
    let mut first = true;
    let sep = |ui: &mut egui::Ui, first: &mut bool| {
        if !*first {
            ui.add_space(8.0);
        }
        *first = false;
    };

    if report.focus_active {
        sep(ui, &mut first);
        if ui
            .add(
                egui::Button::new(RichText::new("Exit Focus").size(11.5))
                    .min_size(Vec2::new(lods.exit_focus_w, 22.0)),
            )
            .on_hover_text("Exit Focus View and restore full volume")
            .clicked()
        {
            session.dispatch(ViewerCommand::SetFocusRoiActive(false));
        }
    }
    if lods.show_slices {
        sep(ui, &mut first);
        draw_lod_group(
            ui,
            row_h,
            "Slices",
            lods.slices_head_w,
            pal.text_secondary,
            "2D slice detail level",
            &lods.slice_metrics,
            fonts,
            pal.text_muted,
        );
    }
    if lods.show_3d {
        sep(ui, &mut first);
        let col = if report.focus_active {
            pal.indicator
        } else {
            pal.text_secondary
        };
        draw_lod_group(
            ui,
            row_h,
            lods.vol_head,
            lods.vol_head_w,
            col,
            "3D volume detail level",
            &lods.vol_metrics,
            fonts,
            pal.text_muted,
        );
    }
    if lods.show_seg {
        sep(ui, &mut first);
        draw_lod_group(
            ui,
            row_h,
            "Seg",
            lods.seg_head_w,
            pal.text_secondary,
            "Segmentation label detail level",
            &lods.seg_metrics,
            fonts,
            pal.text_muted,
        );
        if report.seg_updating {
            ui.add_space(4.0);
            paint_fixed_slot(
                ui,
                lods.seg_updating_w,
                row_h,
                "Updating",
                &fonts.label,
                pal.warn,
                Align2::LEFT_CENTER,
                "Updating segmentation labels",
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_slice_metrics<'a>(
    report: &FrameReport,
    any_visible: bool,
    slice_shown: &str,
    first_label_w: f32,
    shown_label_w: f32,
    lod_label_w: f32,
    slot_w: f32,
    pal: &UiPalette,
) -> Vec<LodMetricSpec<'a>> {
    if !any_visible {
        return vec![LodMetricSpec::new(
            "LOD",
            lod_label_w,
            "—".to_string(),
            slot_w,
            pal.text_muted,
            "No visible channels",
        )];
    }
    if report.is_playing {
        vec![
            LodMetricSpec::new(
                "Play",
                first_label_w,
                fmt_opt_lod(report.planned_slice_lod),
                slot_w,
                pal.text_primary,
                "Detail used during playback",
            ),
            LodMetricSpec::new(
                "Shown",
                shown_label_w,
                slice_shown.to_string(),
                slot_w,
                pal.text_primary,
                "Detail currently shown",
            ),
        ]
    } else {
        vec![
            LodMetricSpec::new(
                "Ideal",
                first_label_w,
                fmt_opt_lod(report.ideal_slice_lod),
                slot_w,
                pal.text_secondary,
                "Detail suited to this view",
            ),
            LodMetricSpec::new(
                "Shown",
                shown_label_w,
                slice_shown.to_string(),
                slot_w,
                pal.text_primary,
                "Detail currently shown",
            ),
        ]
    }
}

#[allow(clippy::too_many_arguments)]
fn build_volume_metrics<'a>(
    report: &FrameReport,
    any_visible: bool,
    vol_shown: Option<u32>,
    first_label_w: f32,
    resident_label_w: f32,
    shown_label_w: f32,
    lod_label_w: f32,
    slot_w: f32,
    pal: &UiPalette,
) -> Vec<LodMetricSpec<'a>> {
    let val_col = if report.focus_active {
        pal.indicator
    } else {
        pal.text_primary
    };
    if !any_visible {
        return vec![LodMetricSpec::new(
            "LOD",
            lod_label_w,
            "—".to_string(),
            slot_w,
            pal.text_muted,
            "No visible channels",
        )];
    }
    if report.is_playing {
        vec![
            LodMetricSpec::new(
                "Play",
                first_label_w,
                fmt_opt_lod(report.planned_volume_lod),
                slot_w,
                val_col,
                "Detail used during playback",
            ),
            LodMetricSpec::new(
                "Resident",
                resident_label_w,
                "—".to_string(),
                slot_w,
                pal.text_muted,
                "Background tail warming pauses during playback",
            ),
            LodMetricSpec::new(
                "Shown",
                shown_label_w,
                fmt_opt_lod(vol_shown),
                slot_w,
                val_col,
                "Detail currently shown",
            ),
        ]
    } else {
        vec![
            LodMetricSpec::new(
                "Ideal",
                first_label_w,
                fmt_opt_lod(report.ideal_volume_lod),
                slot_w,
                pal.text_secondary,
                "Detail suited to this view",
            ),
            LodMetricSpec::new(
                "Resident",
                resident_label_w,
                fmt_opt_lod(report.resident_volume_lod),
                slot_w,
                pal.text_secondary,
                "Detail available in GPU memory",
            ),
            LodMetricSpec::new(
                "Shown",
                shown_label_w,
                fmt_opt_lod(vol_shown),
                slot_w,
                val_col,
                "Detail currently shown",
            ),
        ]
    }
}

fn measure_lod_group(heading_w: f32, metrics: &[LodMetricSpec<'_>]) -> f32 {
    let mut w = heading_w + 5.0;
    for (i, m) in metrics.iter().enumerate() {
        if i > 0 {
            w += 4.0;
        }
        w += m.label_w + 2.5 + m.slot_w;
    }
    w
}

#[allow(clippy::too_many_arguments)]
fn draw_lod_group(
    ui: &mut egui::Ui,
    row_h: f32,
    heading: &str,
    heading_w: f32,
    heading_color: Color32,
    heading_tip: &str,
    metrics: &[LodMetricSpec<'_>],
    fonts: &ReadoutFonts,
    label_color: Color32,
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
    ui.add_space(5.0);
    for (i, m) in metrics.iter().enumerate() {
        if i > 0 {
            ui.add_space(4.0);
        }
        paint_fixed_slot(
            ui,
            m.label_w,
            row_h,
            m.label,
            &fonts.label,
            label_color,
            Align2::RIGHT_CENTER,
            m.tooltip,
        );
        ui.add_space(2.5);
        paint_fixed_slot(
            ui,
            m.slot_w,
            row_h,
            &m.value,
            &fonts.val,
            m.val_color,
            Align2::LEFT_CENTER,
            m.tooltip,
        );
    }
}

fn fmt_opt_lod(lod: Option<u32>) -> String {
    match lod {
        Some(l) => format!("L{l}"),
        None => "—".to_string(),
    }
}
