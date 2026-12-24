use crate::icons::{Icon, IconButtonSpec, toolbar_icon_button, toolbar_icon_button_styled};
use crate::intensity_window::{format_compact_number, integer_reserve, physical_coord_reserve};
use crate::lod_readouts::{build_lod_summary, draw_stable_lod_readouts, draw_transient_readouts};
use crate::theme::{UiPalette, semibold_family};
use crate::viewer_bar::measure_text_width;
use egui::{Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, Vec2};
use m4d_format::dataset_physical_extent;
use m4d_viewer::{FrameReport, PlaybackDirection, PlaybackPhase, ViewerCommand, ViewerSession};
use std::time::Instant;

struct AxisReadout {
    label: &'static str,
    voxel_text: String,
    voxel_w: f32,
    phys_text: Option<String>,
    phys_w: f32,
}

pub(crate) struct ReadoutFonts {
    pub(crate) label: FontId,
    pub(crate) bold: FontId,
    pub(crate) val: FontId,
}

pub fn show_readouts_bar(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    report: &FrameReport,
    is_cpu_fallback: bool,
    now: Instant,
) {
    let pal = UiPalette::from_visuals(ui.visuals());
    let avail_w = ui.available_width().max(120.0);
    let row_h = 30.0;
    let fonts = ReadoutFonts {
        label: FontId::proportional(11.5),
        bold: FontId::new(11.5, semibold_family()),
        val: FontId::monospace(11.5),
    };
    let painter = ui.painter();

    let t_count = session.state().timepoint_count;
    let cur_t = session.state().timepoint;
    let any_visible = session.state().channels.iter().any(|c| c.visible);
    let counter_w = if t_count > 1 {
        measure_text_width(painter, &format!("{t_count}/{t_count}"), &fonts.val) + 4.0
    } else {
        0.0
    };
    let dir_btn_w = if t_count > 1 {
        (measure_text_width(painter, "Forward", &fonts.label).max(measure_text_width(
            painter,
            "Reverse",
            &fonts.label,
        )) + 16.0)
            .ceil()
            .max(58.0)
    } else {
        0.0
    };

    let (axis_readouts, has_hover_inside, hovered_label) =
        build_mouse_readouts(painter, session, &fonts.val);
    let lods = build_lod_summary(
        painter,
        session,
        report,
        any_visible,
        is_cpu_fallback,
        &fonts,
        &pal,
    );

    const DIV_W: f32 = 10.0;
    const EDGE_PAD: f32 = 6.0;
    const GROUP_GAP: f32 = 8.0;

    let left_w = measure_left_width(
        painter,
        t_count,
        counter_w,
        dir_btn_w,
        &axis_readouts,
        hovered_label.as_deref(),
        &fonts,
    );
    let base_overflows = avail_w < left_w + DIV_W + lods.stable_right_w + EDGE_PAD;
    let base_spacer = (avail_w - left_w - lods.stable_right_w - EDGE_PAD).max(0.0);
    let transient_in_gap = !base_overflows
        && lods.transient_w > 0.0
        && base_spacer >= lods.transient_w + GROUP_GAP + DIV_W;

    let prev_floating = ui.spacing().scroll.floating;
    ui.spacing_mut().scroll.floating = true;
    egui::ScrollArea::horizontal()
        .id_salt("readouts-strip")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(row_h);
                ui.spacing_mut().item_spacing.x = 0.0;

                if t_count > 1 {
                    draw_playback_controls(
                        ui,
                        session,
                        &pal,
                        &fonts,
                        row_h,
                        cur_t,
                        t_count,
                        counter_w,
                        dir_btn_w,
                        any_visible,
                        now,
                    );
                    draw_bar_divider(ui, row_h, pal.border);
                }

                draw_mouse_readouts(
                    ui,
                    &pal,
                    &fonts,
                    row_h,
                    &axis_readouts,
                    has_hover_inside,
                    hovered_label.as_deref(),
                );

                if base_overflows {
                    draw_bar_divider(ui, row_h, pal.border);
                } else if transient_in_gap {
                    ui.add_space(base_spacer - lods.transient_w - GROUP_GAP);
                    draw_transient_readouts(ui, session, &lods, &pal, &fonts, row_h);
                    ui.add_space(GROUP_GAP);
                } else if base_spacer > 0.0 {
                    ui.add_space(base_spacer);
                }

                draw_stable_lod_readouts(ui, session, &lods, report, &pal, &fonts, row_h);

                if lods.transient_w > 0.0 && !transient_in_gap {
                    ui.add_space(GROUP_GAP);
                    draw_transient_readouts(ui, session, &lods, &pal, &fonts, row_h);
                }
            });
        });
    ui.spacing_mut().scroll.floating = prev_floating;
}

fn measure_left_width(
    painter: &egui::Painter,
    t_count: u32,
    counter_w: f32,
    dir_btn_w: f32,
    axis_readouts: &[AxisReadout],
    hovered_label: Option<&str>,
    fonts: &ReadoutFonts,
) -> f32 {
    let mut w = 0.0f32;
    if t_count > 1 {
        w += 24.0 + 3.0 + 24.0 + 3.0 + 24.0 + 4.0 + 88.0 + 4.0 + counter_w + 4.0 + dir_btn_w + 10.0;
    }
    w += measure_text_width(painter, "Mouse", &fonts.bold) + 5.0;
    for (i, ax) in axis_readouts.iter().enumerate() {
        if i > 0 {
            w += 4.0;
        }
        w += measure_text_width(painter, ax.label, &fonts.label) + 2.0 + ax.voxel_w;
        if ax.phys_text.is_some() {
            w += 3.0 + ax.phys_w;
        }
    }
    if let Some(lbl) = hovered_label {
        w += 6.0 + measure_text_width(painter, lbl, &fonts.val);
    }
    w
}

fn build_mouse_readouts(
    painter: &egui::Painter,
    session: &ViewerSession,
    val_font: &FontId,
) -> (Vec<AxisReadout>, bool, Option<String>) {
    let m = session.manifest();
    let dims = m.dimensions_xyz;
    let unit = session.state().effective_physical_unit(m);
    let extent_um = dataset_physical_extent(m);
    let spacing_um = m.effective_spacing_micrometers();
    let hover = session.state().hover.as_ref().filter(|h| h.hit);
    let hover_inside = hover.filter(|h| {
        let vx = h.voxel_pos.x.floor() as i64;
        let vy = h.voxel_pos.y.floor() as i64;
        let vz = h.voxel_pos.z.floor() as i64;
        vx >= 0
            && vy >= 0
            && vz >= 0
            && (vx as u32) < dims[0]
            && (vy as u32) < dims[1]
            && (vz as u32) < dims[2]
    });
    let hovered_label = hover_inside.and_then(|h| {
        let v = [
            h.voxel_pos.x.floor() as u32,
            h.voxel_pos.y.floor() as u32,
            h.voxel_pos.z.floor() as u32,
        ];
        let lid = session
            .annotations()
            .sample_visible_label_cached(session.displayed_timepoint(), v);
        (lid != 0).then(|| format!("[{}]", session.annotations().label_display_name(lid)))
    });
    let em_dash_w = measure_text_width(painter, "—", val_font);
    let paren_dash_w = measure_text_width(painter, "(—)", val_font);
    let axes = [
        (0usize, "x", extent_um.x, spacing_um[0]),
        (1usize, "y", extent_um.y, spacing_um[1]),
        (2usize, "z", extent_um.z, spacing_um[2]),
    ];
    let readouts = axes
        .into_iter()
        .map(|(axis, lbl, ext_u, sp_u)| {
            let vox_reserve = integer_reserve(f64::from(dims[axis].saturating_sub(1)));
            let voxel_w = measure_text_width(painter, &vox_reserve, val_font).max(em_dash_w) + 2.0;
            let voxel_text = match hover_inside {
                Some(h) => {
                    let v = match axis {
                        0 => h.voxel_pos.x.floor() as i64,
                        1 => h.voxel_pos.y.floor() as i64,
                        _ => h.voxel_pos.z.floor() as i64,
                    };
                    v.to_string()
                }
                None => "—".to_string(),
            };
            let (phys_text, phys_w) = if let Some(u) = unit {
                let reserve = physical_coord_reserve(ext_u, sp_u, u);
                let pw = measure_text_width(painter, &reserve, val_font).max(paren_dash_w) + 2.0;
                let txt = match hover_inside {
                    Some(h) => {
                        let w_um = match axis {
                            0 => h.world_pos.x,
                            1 => h.world_pos.y,
                            _ => h.world_pos.z,
                        };
                        let scale = 1.0 / u.micrometers_per_unit();
                        let res = (sp_u * scale * 0.1).max(1e-12);
                        format!(
                            "({} {})",
                            format_compact_number(w_um * scale, Some(res)),
                            u.symbol()
                        )
                    }
                    None => "(—)".to_string(),
                };
                (Some(txt), pw)
            } else {
                (None, 0.0)
            };
            AxisReadout {
                label: lbl,
                voxel_text,
                voxel_w,
                phys_text,
                phys_w,
            }
        })
        .collect();
    (readouts, hover_inside.is_some(), hovered_label)
}

#[allow(clippy::too_many_arguments)]
fn draw_playback_controls(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
    cur_t: u32,
    t_count: u32,
    counter_w: f32,
    dir_btn_w: f32,
    any_visible: bool,
    now: Instant,
) {
    let live_phase = session.playback().phase();
    let playing = live_phase != PlaybackPhase::Stopped;
    if toolbar_icon_button(ui, Icon::SkipBack, 24.0, false, !playing, "Previous frame").clicked() {
        session.dispatch(ViewerCommand::StepTimepoint(-1));
        let next_t = session.state().timepoint;
        session.playback_mut().on_manual_seek(next_t, now);
    }
    ui.add_space(3.0);
    let (play_icon, play_label, play_tip, play_accent) = match live_phase {
        PlaybackPhase::Stopped => (Icon::Play, "Play", "Play", None),
        PlaybackPhase::Preparing => (Icon::Stop, "Stop", "Stop (preparing)", Some(pal.warn)),
        PlaybackPhase::Advancing => (Icon::Stop, "Stop", "Stop", None),
        PlaybackPhase::Delayed => (
            Icon::Stop,
            "Stop",
            "Stop (waiting for frames)",
            Some(pal.warn),
        ),
    };
    if toolbar_icon_button_styled(
        ui,
        &IconButtonSpec {
            icon: play_icon,
            size: 24.0,
            selected: playing,
            enabled: any_visible || playing,
            accessible_label: play_label,
            tooltip: play_tip,
            accent: play_accent,
        },
    )
    .clicked()
    {
        session.toggle_playback(now);
    }
    ui.add_space(3.0);
    if toolbar_icon_button(ui, Icon::SkipForward, 24.0, false, !playing, "Next frame").clicked() {
        session.dispatch(ViewerCommand::StepTimepoint(1));
        let next_t = session.state().timepoint;
        session.playback_mut().on_manual_seek(next_t, now);
    }
    ui.add_space(4.0);

    let prev_w = ui.spacing().slider_width;
    ui.spacing_mut().slider_width = 88.0;
    let mut t_slider = cur_t;
    if ui
        .add_enabled(
            !playing,
            egui::Slider::new(&mut t_slider, 0..=t_count.saturating_sub(1)).show_value(false),
        )
        .on_hover_text("Current timepoint")
        .changed()
    {
        session.dispatch(ViewerCommand::SetTimepoint(t_slider));
        session.playback_mut().on_manual_seek(t_slider, now);
    }
    ui.spacing_mut().slider_width = prev_w;
    ui.add_space(4.0);

    paint_fixed_slot(
        ui,
        counter_w,
        row_h,
        &format!("{}/{t_count}", cur_t + 1),
        &fonts.val,
        pal.text_primary,
        Align2::RIGHT_CENTER,
        "Current frame / total frames",
    );
    ui.add_space(4.0);

    let dir = session.playback().direction();
    let is_rev = dir == PlaybackDirection::Reverse;
    let dir_lbl = match dir {
        PlaybackDirection::Forward => "Forward",
        PlaybackDirection::Reverse => "Reverse",
    };
    let dir_btn = egui::Button::new(RichText::new(dir_lbl).size(11.5).color(if is_rev {
        pal.text_primary
    } else {
        pal.text_secondary
    }))
    .fill(if is_rev { pal.highlight } else { pal.control })
    .stroke(Stroke::new(
        1.0,
        if is_rev { pal.indicator } else { pal.border },
    ))
    .min_size(Vec2::new(dir_btn_w, 24.0));
    if ui
        .add(dir_btn)
        .on_hover_text("Toggle playback direction")
        .clicked()
    {
        session.playback_mut().toggle_direction(cur_t, now);
    }
}

fn draw_mouse_readouts(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
    axis_readouts: &[AxisReadout],
    has_hover_inside: bool,
    hovered_label: Option<&str>,
) {
    ui.label(
        RichText::new("Mouse")
            .font(fonts.bold.clone())
            .color(pal.text_secondary),
    )
    .on_hover_text("Pointer position in the volume");
    ui.add_space(5.0);

    let vox_color = if has_hover_inside {
        pal.text_primary
    } else {
        pal.text_muted
    };
    let phys_color = if has_hover_inside {
        pal.text_secondary
    } else {
        pal.text_muted
    };
    for (i, ax) in axis_readouts.iter().enumerate() {
        if i > 0 {
            ui.add_space(4.0);
        }
        ui.label(
            RichText::new(ax.label)
                .font(fonts.label.clone())
                .color(pal.text_muted),
        );
        ui.add_space(2.0);
        paint_fixed_slot(
            ui,
            ax.voxel_w,
            row_h,
            &ax.voxel_text,
            &fonts.val,
            vox_color,
            Align2::RIGHT_CENTER,
            "Pointer position in voxels",
        );
        if let Some(ref phys) = ax.phys_text {
            ui.add_space(3.0);
            paint_fixed_slot(
                ui,
                ax.phys_w,
                row_h,
                phys,
                &fonts.val,
                phys_color,
                Align2::LEFT_CENTER,
                "Pointer position in physical units",
            );
        }
    }
    if let Some(lbl) = hovered_label {
        ui.add_space(6.0);
        ui.label(
            RichText::new(lbl)
                .font(fonts.val.clone())
                .color(pal.indicator),
        )
        .on_hover_text("Segmentation label under pointer");
    }
}

fn draw_bar_divider(ui: &mut egui::Ui, row_h: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(10.0, row_h), Sense::hover());
    let x = rect.center().x;
    ui.painter().line_segment(
        [
            Pos2::new(x, rect.top() + 5.0),
            Pos2::new(x, rect.bottom() - 5.0),
        ],
        Stroke::new(1.0, color),
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_fixed_slot(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    text: &str,
    font: &FontId,
    color: Color32,
    align: Align2,
    tooltip: &str,
) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width.max(1.0), height), Sense::hover());
    let anchor = match align {
        Align2::RIGHT_CENTER => Pos2::new(rect.right(), rect.center().y),
        Align2::CENTER_CENTER => rect.center(),
        _ => Pos2::new(rect.left(), rect.center().y),
    };
    ui.painter_at(rect)
        .text(anchor, align, text, font.clone(), color);
    resp.on_hover_text(tooltip);
}
