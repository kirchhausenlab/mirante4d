use crate::readouts_bar::{ReadoutFonts, paint_fixed_slot};
use crate::theme::UiPalette;
use crate::tooltips::allocate_hover_exact_size;
use crate::viewer_bar::measure_text_width;
use egui::{Align2, Color32, Vec2};
use m4d_viewer::{FrameReport, PanelKind, ViewerSession};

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

const HEAD_GAP: f32 = 4.0;
const GROUP_GAP: f32 = 8.0;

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

    let slices_group_w = slices_head_w + HEAD_GAP + lod_slot_w + slash_w + lod_slot_w;
    let vol_group_w =
        vol_head_w + HEAD_GAP + lod_slot_w + slash_w + lod_slot_w + slash_w + lod_slot_w;
    let seg_group_w = seg_head_w + HEAD_GAP + seg_slot_w;
    let mut lod_reserved_w = slices_group_w + GROUP_GAP + vol_group_w;
    if show_seg {
        lod_reserved_w += GROUP_GAP + seg_group_w;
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
        allocate_hover_exact_size(ui, Vec2::new(lods.slices_group_w, row_h));
    }

    ui.add_space(GROUP_GAP);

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
        allocate_hover_exact_size(ui, Vec2::new(lods.vol_group_w, row_h));
    }

    if lods.show_seg
        && let Some(ref slot) = lods.seg_slot
    {
        ui.add_space(GROUP_GAP);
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
        ui.add_space(HEAD_GAP);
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
    ui.add_space(HEAD_GAP);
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
                heading_tip,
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
