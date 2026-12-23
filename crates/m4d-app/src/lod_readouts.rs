use crate::readouts_bar::{ReadoutFonts, paint_fixed_slot};
use crate::theme::UiPalette;
use crate::viewer_bar::measure_text_width;
use egui::{Align2, Color32, RichText, Vec2};
use m4d_viewer::{FrameReport, PanelKind, ViewerCommand, ViewerSession};

struct LodMetricSpec<'a> {
    label: &'a str,
    value: String,
    slot_w: f32,
    val_color: Color32,
    tooltip: &'a str,
}

impl<'a> LodMetricSpec<'a> {
    fn new(
        label: &'a str,
        value: String,
        slot_w: f32,
        val_color: Color32,
        tooltip: &'a str,
    ) -> Self {
        Self {
            label,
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
    vol_head: &'static str,
    slice_metrics: Vec<LodMetricSpec<'a>>,
    vol_metrics: Vec<LodMetricSpec<'a>>,
    seg_metrics: Vec<LodMetricSpec<'a>>,
    failed_text: Option<String>,
    loading_text: Option<String>,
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
        .max(17.0);
    let seg_slot_w = measure_text_width(painter, "L9/L9", &fonts.val).max(measure_text_width(
        painter,
        &seg_shown_text,
        &fonts.val,
    ));
    let failed_n = report.residency.failed_bricks;
    let failed_text = (failed_n > 0).then(|| {
        if failed_n == 1 {
            "1 failed brick".to_string()
        } else {
            format!("{failed_n} failed bricks")
        }
    });
    let loading_text = (report.active_brick_count > 0
        && report.ready_brick_count < report.active_brick_count)
        .then(|| {
            format!(
                "Loading {}/{}",
                report.ready_brick_count, report.active_brick_count
            )
        });

    let slice_metrics = if show_slices {
        build_slice_metrics(report, any_visible, &slice_shown, lod_slot_w, pal)
    } else {
        Vec::new()
    };
    let vol_metrics = if show_3d {
        build_volume_metrics(report, any_visible, vol_shown, lod_slot_w, pal)
    } else {
        Vec::new()
    };
    let seg_metrics = if show_seg {
        vec![LodMetricSpec::new(
            "Shown",
            seg_shown_text,
            seg_slot_w,
            pal.text_primary,
            "Segmentation detail currently shown",
        )]
    } else {
        Vec::new()
    };

    LodSummary {
        show_slices,
        show_3d,
        show_seg,
        vol_head: if report.focus_active {
            "Focus 3D"
        } else {
            "3D"
        },
        slice_metrics,
        vol_metrics,
        seg_metrics,
        failed_text,
        loading_text,
    }
}

pub(crate) fn measure_lod_readouts(
    painter: &egui::Painter,
    lods: &LodSummary<'_>,
    report: &FrameReport,
    is_cpu_fallback: bool,
    fonts: &ReadoutFonts,
) -> f32 {
    let mut right_w = 0.0f32;
    let mut add = |w: f32| {
        if right_w > 0.0 {
            right_w += 8.0;
        }
        right_w += w;
    };
    if is_cpu_fallback {
        add(measure_text_width(painter, "CPU fallback", &fonts.val));
    }
    if let Some(ref ft) = lods.failed_text {
        let retry_w = (measure_text_width(painter, "Retry", &fonts.label) + 16.0).max(44.0);
        add(measure_text_width(painter, ft, &fonts.val) + 4.0 + retry_w);
    }
    if let Some(ref lt) = lods.loading_text {
        add(measure_text_width(painter, lt, &fonts.val));
    }
    if report.focus_active {
        add(64.0);
    }
    if lods.show_slices {
        add(measure_lod_group(
            painter,
            "Slices",
            &lods.slice_metrics,
            fonts,
        ));
    }
    if lods.show_3d {
        add(measure_lod_group(
            painter,
            lods.vol_head,
            &lods.vol_metrics,
            fonts,
        ));
    }
    if lods.show_seg {
        let mut gw = measure_lod_group(painter, "Seg", &lods.seg_metrics, fonts);
        if report.seg_updating {
            gw += 4.0 + measure_text_width(painter, "Updating", &fonts.label);
        }
        add(gw);
    }
    right_w
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_lod_readouts(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    lods: &LodSummary<'_>,
    report: &FrameReport,
    is_cpu_fallback: bool,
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

    if is_cpu_fallback {
        sep(ui, &mut first);
        ui.label(
            RichText::new("CPU fallback")
                .font(fonts.val.clone())
                .color(pal.warn),
        )
        .on_hover_text("Rendering on software adapter");
    }
    if let Some(ref ft) = lods.failed_text {
        sep(ui, &mut first);
        let err_tip = session.last_decode_error().unwrap_or("Brick decode failed");
        ui.label(RichText::new(ft).font(fonts.val.clone()).color(pal.error))
            .on_hover_text(err_tip);
        ui.add_space(4.0);
        if ui
            .add(
                egui::Button::new(RichText::new("Retry").size(11.5))
                    .min_size(Vec2::new(44.0, 22.0)),
            )
            .on_hover_text("Retry failed brick reads")
            .clicked()
        {
            session.retry_failed_bricks();
        }
    }
    if let Some(ref lt) = lods.loading_text {
        sep(ui, &mut first);
        ui.label(RichText::new(lt).font(fonts.val.clone()).color(pal.warn))
            .on_hover_text("Bricks loaded into GPU atlas");
    }
    if report.focus_active {
        sep(ui, &mut first);
        if ui
            .add(
                egui::Button::new(RichText::new("Exit Focus").size(11.5))
                    .min_size(Vec2::new(64.0, 22.0)),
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
            pal.text_secondary,
            "Segmentation label detail level",
            &lods.seg_metrics,
            fonts,
            pal.text_muted,
        );
        if report.seg_updating {
            ui.add_space(4.0);
            ui.label(
                RichText::new("Updating")
                    .font(fonts.label.clone())
                    .color(pal.warn),
            );
        }
    }
}

fn build_slice_metrics<'a>(
    report: &FrameReport,
    any_visible: bool,
    slice_shown: &str,
    slot_w: f32,
    pal: &UiPalette,
) -> Vec<LodMetricSpec<'a>> {
    if !any_visible {
        return vec![LodMetricSpec::new(
            "LOD",
            "—".to_string(),
            slot_w,
            pal.text_muted,
            "No visible channels",
        )];
    }
    if report.is_playing {
        vec![
            LodMetricSpec::new(
                "Playback",
                fmt_opt_lod(report.planned_slice_lod),
                slot_w,
                pal.text_primary,
                "Detail used during playback",
            ),
            LodMetricSpec::new(
                "Shown",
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
                fmt_opt_lod(report.ideal_slice_lod),
                slot_w,
                pal.text_secondary,
                "Detail suited to this view",
            ),
            LodMetricSpec::new(
                "Shown",
                slice_shown.to_string(),
                slot_w,
                pal.text_primary,
                "Detail currently shown",
            ),
        ]
    }
}

fn build_volume_metrics<'a>(
    report: &FrameReport,
    any_visible: bool,
    vol_shown: Option<u32>,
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
            "—".to_string(),
            slot_w,
            pal.text_muted,
            "No visible channels",
        )];
    }
    if report.is_playing {
        vec![
            LodMetricSpec::new(
                "Playback",
                fmt_opt_lod(report.planned_volume_lod),
                slot_w,
                val_col,
                "Detail used during playback",
            ),
            LodMetricSpec::new(
                "Shown",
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
                fmt_opt_lod(report.ideal_volume_lod),
                slot_w,
                pal.text_secondary,
                "Detail suited to this view",
            ),
            LodMetricSpec::new(
                "Resident",
                fmt_opt_lod(report.resident_volume_lod),
                slot_w,
                pal.text_secondary,
                "Detail available in GPU memory",
            ),
            LodMetricSpec::new(
                "Shown",
                fmt_opt_lod(vol_shown),
                slot_w,
                val_col,
                "Detail currently shown",
            ),
        ]
    }
}

fn measure_lod_group(
    painter: &egui::Painter,
    heading: &str,
    metrics: &[LodMetricSpec<'_>],
    fonts: &ReadoutFonts,
) -> f32 {
    let mut w = measure_text_width(painter, heading, &fonts.bold) + 5.0;
    for (i, m) in metrics.iter().enumerate() {
        if i > 0 {
            w += 4.0;
        }
        w += measure_text_width(painter, m.label, &fonts.label) + 2.5 + m.slot_w;
    }
    w
}

#[allow(clippy::too_many_arguments)]
fn draw_lod_group(
    ui: &mut egui::Ui,
    row_h: f32,
    heading: &str,
    heading_color: Color32,
    heading_tip: &str,
    metrics: &[LodMetricSpec<'_>],
    fonts: &ReadoutFonts,
    label_color: Color32,
) {
    ui.label(
        RichText::new(heading)
            .font(fonts.bold.clone())
            .color(heading_color),
    )
    .on_hover_text(heading_tip);
    ui.add_space(5.0);
    for (i, m) in metrics.iter().enumerate() {
        if i > 0 {
            ui.add_space(4.0);
        }
        ui.label(
            RichText::new(m.label)
                .font(fonts.label.clone())
                .color(label_color),
        )
        .on_hover_text(m.tooltip);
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
