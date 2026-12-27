use crate::icons::{Icon, IconButtonSpec, toolbar_icon_button, toolbar_icon_button_styled};
use crate::intensity_window::{format_compact_number, integer_reserve, physical_coord_reserve};
use crate::lod_readouts::{build_transient_readouts, draw_transient_readouts};
use crate::roi_icons::roi_tool_button;
use crate::theme::{UiPalette, semibold_family};
use crate::viewer_bar::{measure_text_width, truncate_to_width};
use egui::{
    Align, Align2, Color32, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke, UiBuilder, Vec2,
};
use m4d_format::{PhysicalUnit, dataset_physical_extent};
use m4d_viewer::{
    ActiveTool, FrameReport, PlaybackDirection, PlaybackPhase, RoiToolKind, ViewerCommand,
    ViewerSession,
};
use std::time::Instant;

struct AxisReadout {
    label: &'static str,
    label_w: f32,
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

pub(crate) fn readout_fonts() -> ReadoutFonts {
    ReadoutFonts {
        label: FontId::proportional(11.5),
        bold: FontId::new(11.5, semibold_family()),
        val: FontId::monospace(11.5),
    }
}

const ROI_GAP: f32 = 4.0;
const DIV_W: f32 = 10.0;
const EDGE_PAD: f32 = 10.0;
const MIN_MIDDLE_SLACK: f32 = 160.0;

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
    let fonts = readout_fonts();
    let painter = ui.painter();

    let t_count = session.state().timepoint_count;
    let cur_t = session.state().timepoint;
    let any_visible = session.state().channels.iter().any(|c| c.visible);
    let counter_w = if t_count > 1 {
        (measure_text_width(painter, &format!("{t_count}/{t_count}"), &fonts.val) + 4.0).ceil()
    } else {
        0.0
    };
    let dir_pad = (ui.spacing().button_padding.x * 2.0 + 2.0).max(16.0);
    let dir_btn_w = if t_count > 1 {
        (measure_text_width(painter, "Forward", &fonts.label).max(measure_text_width(
            painter,
            "Reverse",
            &fonts.label,
        )) + dir_pad)
            .ceil()
            .max(58.0)
    } else {
        0.0
    };

    let (mouse_head_w, axis_readouts, has_hover_inside, hovered_label, mouse_w) =
        build_mouse_readouts(painter, session, &fonts);

    let roi_group_w = 24.0 * 3.0 + ROI_GAP * 2.0 + DIV_W;
    let non_slider_left_w = if t_count > 1 {
        (24.0 + 3.0 + 24.0 + 3.0 + 24.0 + 4.0 + 4.0 + counter_w + 4.0 + dir_btn_w + DIV_W)
            + roi_group_w
    } else {
        roi_group_w
    };
    let (slider_w, left_w) = if t_count > 1 {
        let sw = (avail_w - non_slider_left_w - mouse_w - MIN_MIDDLE_SLACK).clamp(110.0, 280.0);
        (sw, non_slider_left_w + sw)
    } else {
        (0.0, non_slider_left_w)
    };

    let transient = build_transient_readouts(painter, session, report, is_cpu_fallback, &fonts);
    let normal_mode = avail_w >= left_w + mouse_w + EDGE_PAD + transient.required_interactive_w;

    let prev_floating = ui.spacing().scroll.floating;
    ui.spacing_mut().scroll.floating = true;
    let mut scroll_area = egui::ScrollArea::horizontal()
        .id_salt("readouts-strip")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
    if normal_mode {
        scroll_area = scroll_area.horizontal_scroll_offset(0.0);
    }
    scroll_area.show(ui, |ui| {
        if normal_mode {
            let (_, row_rect) = ui.allocate_space(Vec2::new(avail_w, row_h));

            let left_rect = Rect::from_min_max(
                row_rect.min,
                Pos2::new(row_rect.left() + left_w, row_rect.bottom()),
            );
            let mut left_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt("readouts-left")
                    .max_rect(left_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            left_ui.set_clip_rect(left_rect.intersect(ui.clip_rect()));
            left_ui.spacing_mut().item_spacing.x = 0.0;
            draw_left_cluster(
                &mut left_ui,
                session,
                &pal,
                &fonts,
                row_h,
                cur_t,
                t_count,
                slider_w,
                counter_w,
                dir_btn_w,
                any_visible,
                now,
            );

            let mouse_rect = Rect::from_min_max(
                Pos2::new(row_rect.right() - mouse_w, row_rect.top()),
                row_rect.max,
            );
            let mut mouse_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt("readouts-mouse")
                    .max_rect(mouse_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            mouse_ui.set_clip_rect(mouse_rect.intersect(ui.clip_rect()));
            mouse_ui.spacing_mut().item_spacing.x = 0.0;
            draw_mouse_readouts(
                &mut mouse_ui,
                &pal,
                &fonts,
                row_h,
                mouse_head_w,
                &axis_readouts,
                has_hover_inside,
            );

            let middle_rect = Rect::from_min_max(
                Pos2::new(row_rect.left() + left_w + 4.0, row_rect.top()),
                Pos2::new(mouse_rect.left() - 6.0, row_rect.bottom()),
            );
            if middle_rect.width() >= 1.0 {
                let mut mid_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt("readouts-middle")
                        .max_rect(middle_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                mid_ui.set_clip_rect(middle_rect.intersect(ui.clip_rect()));
                mid_ui.spacing_mut().item_spacing.x = 0.0;
                let hovered_reserve = hovered_label
                    .as_ref()
                    .map(|lbl| measure_text_width(mid_ui.painter(), lbl, &fonts.val).ceil() + 7.0)
                    .unwrap_or(0.0);
                let optional_right_x =
                    (middle_rect.right() - hovered_reserve).max(middle_rect.left());
                let left_used_x = draw_transient_readouts(
                    &mut mid_ui,
                    session,
                    &transient,
                    &pal,
                    &fonts,
                    row_h,
                    Some(optional_right_x),
                );
                if let Some(ref lbl) = hovered_label {
                    let label_left = if left_used_x > middle_rect.left() + 0.5 {
                        left_used_x + 6.0
                    } else {
                        middle_rect.left()
                    };
                    let label_avail = middle_rect.right() - label_left;
                    if label_avail >= 16.0 {
                        let (disp, _) =
                            truncate_to_width(mid_ui.painter(), lbl, &fonts.val, label_avail);
                        let disp_w = measure_text_width(mid_ui.painter(), &disp, &fonts.val)
                            .ceil()
                            .min(label_avail);
                        let label_rect = Rect::from_min_max(
                            Pos2::new(
                                (middle_rect.right() - disp_w).max(label_left),
                                middle_rect.top(),
                            ),
                            Pos2::new(middle_rect.right(), middle_rect.bottom()),
                        );
                        let painter = mid_ui.painter_at(label_rect.intersect(mid_ui.clip_rect()));
                        painter.text(
                            Pos2::new(label_rect.right(), label_rect.center().y),
                            Align2::RIGHT_CENTER,
                            &disp,
                            fonts.val.clone(),
                            pal.indicator,
                        );
                        let resp = mid_ui.interact(
                            label_rect,
                            mid_ui.make_persistent_id("readouts-hovered-label"),
                            Sense::hover(),
                        );
                        resp.on_hover_text("Segmentation label under pointer");
                    }
                }
            }
        } else {
            ui.horizontal(|ui| {
                ui.set_height(row_h);
                ui.spacing_mut().item_spacing.x = 0.0;
                draw_left_cluster(
                    ui,
                    session,
                    &pal,
                    &fonts,
                    row_h,
                    cur_t,
                    t_count,
                    slider_w,
                    counter_w,
                    dir_btn_w,
                    any_visible,
                    now,
                );
                if transient.has_any {
                    ui.add_space(4.0);
                    draw_transient_readouts(ui, session, &transient, &pal, &fonts, row_h, None);
                    draw_bar_divider(ui, row_h, pal.border);
                }
                if let Some(ref lbl) = hovered_label {
                    if !transient.has_any {
                        ui.add_space(4.0);
                    }
                    let lbl_w = measure_text_width(ui.painter(), lbl, &fonts.val).ceil() + 1.0;
                    paint_fixed_slot(
                        ui,
                        lbl_w,
                        row_h,
                        lbl,
                        &fonts.val,
                        pal.indicator,
                        Align2::LEFT_CENTER,
                        "Segmentation label under pointer",
                    );
                    ui.add_space(6.0);
                } else if !transient.has_any {
                    ui.add_space(4.0);
                }
                draw_mouse_readouts(
                    ui,
                    &pal,
                    &fonts,
                    row_h,
                    mouse_head_w,
                    &axis_readouts,
                    has_hover_inside,
                );
            });
        }
    });
    ui.spacing_mut().scroll.floating = prev_floating;
}

#[allow(clippy::too_many_arguments)]
fn draw_left_cluster(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
    cur_t: u32,
    t_count: u32,
    slider_w: f32,
    counter_w: f32,
    dir_btn_w: f32,
    any_visible: bool,
    now: Instant,
) {
    if t_count > 1 {
        draw_playback_controls(
            ui,
            session,
            pal,
            fonts,
            row_h,
            cur_t,
            t_count,
            slider_w,
            counter_w,
            dir_btn_w,
            any_visible,
            now,
        );
        draw_bar_divider(ui, row_h, pal.border);
    }

    let active_tool = session.state().active_tool;
    for (i, (kind, tip)) in [
        (RoiToolKind::Line, "Line ROI (Ctrl+Left)"),
        (RoiToolKind::Box, "Box ROI (Ctrl+Left)"),
        (RoiToolKind::Ellipsoid, "Ellipse ROI (Ctrl+Left)"),
    ]
    .into_iter()
    .enumerate()
    {
        if i > 0 {
            ui.add_space(ROI_GAP);
        }
        let selected = active_tool == ActiveTool::Roi(kind);
        if roi_tool_button(ui, kind, selected, 24.0, tip).clicked() {
            let next = if selected {
                ActiveTool::Hand
            } else {
                ActiveTool::Roi(kind)
            };
            session.dispatch(ViewerCommand::SetActiveTool(next));
        }
    }
    draw_bar_divider(ui, row_h, pal.border);
}

fn build_mouse_readouts(
    painter: &egui::Painter,
    session: &ViewerSession,
    fonts: &ReadoutFonts,
) -> (f32, Vec<AxisReadout>, bool, Option<String>, f32) {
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

    let em_dash_w = measure_text_width(painter, "—", &fonts.val);
    let paren_dash_w = measure_text_width(painter, "(—)", &fonts.val);
    let mouse_head_w = measure_text_width(painter, "Mouse", &fonts.bold).ceil() + 1.0;

    let axes = [
        (0usize, "x", extent_um.x, spacing_um[0]),
        (1usize, "y", extent_um.y, spacing_um[1]),
        (2usize, "z", extent_um.z, spacing_um[2]),
    ];
    let readouts: Vec<AxisReadout> = axes
        .into_iter()
        .map(|(axis, lbl, ext_u, sp_u)| {
            let label_w = measure_text_width(painter, lbl, &fonts.label).ceil() + 1.0;
            let vox_reserve = integer_reserve(f64::from(dims[axis].saturating_sub(1)));
            let voxel_w = measure_text_width(painter, &vox_reserve, &fonts.val)
                .max(em_dash_w)
                .ceil()
                + 2.0;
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
                let mut pw = paren_dash_w;
                for cand in [
                    PhysicalUnit::Angstrom,
                    PhysicalUnit::Nanometer,
                    PhysicalUnit::Micrometer,
                    PhysicalUnit::Millimeter,
                ] {
                    let reserve = physical_coord_reserve(ext_u, sp_u, cand);
                    pw = pw.max(measure_text_width(painter, &reserve, &fonts.val));
                }
                if u == PhysicalUnit::Centimeter {
                    let reserve = physical_coord_reserve(ext_u, sp_u, u);
                    pw = pw.max(measure_text_width(painter, &reserve, &fonts.val));
                }
                let pw = pw.ceil() + 2.0;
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
                label_w,
                voxel_text,
                voxel_w,
                phys_text,
                phys_w,
            }
        })
        .collect();

    let mut mouse_w = mouse_head_w + 5.0;
    for (i, ax) in readouts.iter().enumerate() {
        if i > 0 {
            mouse_w += 4.0;
        }
        mouse_w += ax.label_w + 2.0 + ax.voxel_w;
        if ax.phys_text.is_some() {
            mouse_w += 3.0 + ax.phys_w;
        }
    }

    (
        mouse_head_w,
        readouts,
        hover_inside.is_some(),
        hovered_label,
        mouse_w,
    )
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
    slider_w: f32,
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
    ui.spacing_mut().slider_width = slider_w;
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
    mouse_head_w: f32,
    axis_readouts: &[AxisReadout],
    has_hover_inside: bool,
) {
    paint_fixed_slot(
        ui,
        mouse_head_w,
        row_h,
        "Mouse",
        &fonts.bold,
        pal.text_secondary,
        Align2::LEFT_CENTER,
        "Pointer position in the volume",
    );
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
        paint_fixed_slot(
            ui,
            ax.label_w,
            row_h,
            ax.label,
            &fonts.label,
            pal.text_muted,
            Align2::LEFT_CENTER,
            "",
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
}

pub(crate) fn draw_bar_divider(ui: &mut egui::Ui, row_h: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(DIV_W, row_h), Sense::hover());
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
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip);
    }
}
