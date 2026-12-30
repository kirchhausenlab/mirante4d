use crate::channels_bar::show_channels_bar;
use crate::icons::{Icon, IconButtonSpec, toolbar_icon_button, toolbar_icon_button_styled};
use crate::intensity_window::integer_reserve;
use crate::theme::{UiPalette, UiSurface, semibold_family};
use crate::tooltips::{allocate_hover_exact_size, with_tooltip};
use crate::viewer_bar::{
    TOP_ROW_HEIGHT, TopBarAction, configure_row_scroll_style, draw_dataset_name_button,
    estimate_dataset_name_button_w, measure_text_width,
};
use crate::widgets::{show_slider_u32, toggle_button};
use egui::{Align, Align2, Color32, FontId, Layout, Pos2, RichText, UiBuilder, Vec2};
use m4d_viewer::{PlaybackDirection, PlaybackPhase, ViewerCommand, ViewerSession};
use std::time::Instant;

pub(crate) struct VoxelAxisReadout {
    label: &'static str,
    label_tip: &'static str,
    label_w: f32,
    voxel_text: String,
    voxel_w: f32,
}

pub(crate) struct MouseReadout {
    head_w: f32,
    axes: [VoxelAxisReadout; 3],
    has_hover_inside: bool,
    pub(crate) hovered_label: Option<String>,
    pub(crate) total_w: f32,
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

pub fn show_top_menu_row2(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    active_tab_id: u64,
    is_temporary: bool,
    now: Instant,
) -> Option<TopBarAction> {
    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());
    let row_w = ui.available_width().max(120.0);
    let row_h = TOP_ROW_HEIGHT;
    let fonts = readout_fonts();
    let painter = ui.painter();

    let t_count = session.state().timepoint_count;
    let cur_t = session.state().timepoint;
    let any_visible = session.state().channels.iter().any(|c| c.visible);
    let seg_busy = session.annotations().is_seg_job_running();
    let stroke_active = session.annotations().has_active_seg_stroke();

    let max_ds_btn_w = (row_w * 0.18).clamp(72.0, 200.0);
    let ds_est_w = estimate_dataset_name_button_w(ui, session, max_ds_btn_w, is_temporary);

    let counter_w = if t_count > 1 {
        (measure_text_width(painter, &format!("{t_count}/{t_count}"), &fonts.val) + 4.0).ceil()
    } else {
        0.0
    };
    let dir_pad = (ui.spacing().button_padding.x * 2.0 + 2.0).max(16.0);
    let dir_font = FontId::proportional(11.5);
    let dir_btn_w = if t_count > 1 {
        (measure_text_width(painter, "Reverse", &dir_font) + dir_pad)
            .ceil()
            .max(58.0)
    } else {
        0.0
    };
    let pb_fixed_w = if t_count > 1 {
        24.0 + 3.0 + 24.0 + 3.0 + 24.0 + 4.0 + 4.0 + counter_w + 4.0 + dir_btn_w
    } else {
        0.0
    };
    let slider_w = if t_count > 1 {
        (row_w - ds_est_w - 8.0 - pb_fixed_w - 8.0 - 140.0).clamp(64.0, 240.0)
    } else {
        0.0
    };
    let est_ch_w = row_w
        - ds_est_w
        - if t_count > 1 {
            8.0 + pb_fixed_w + slider_w
        } else {
            0.0
        }
        - 8.0;
    let scroll_row2 = est_ch_w < 72.0;

    let (_, row_rect) = ui.allocate_space(Vec2::new(row_w, row_h));
    let mut row_host = ui.new_child(
        UiBuilder::new()
            .id_salt("topbar-row2-host")
            .max_rect(row_rect)
            .layout(Layout::top_down(Align::Min)),
    );
    row_host.set_clip_rect(row_rect.intersect(ui.clip_rect()));
    configure_row_scroll_style(&mut row_host);

    let mut scroll = egui::ScrollArea::horizontal()
        .id_salt("topbar-row2-scroll")
        .min_scrolled_width(0.0)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
    if !scroll_row2 {
        scroll = scroll.horizontal_scroll_offset(0.0);
    }
    scroll.show(&mut row_host, |ui| {
        let row_end_x = ui.cursor().left() + row_w;
        ui.allocate_ui_with_layout(
            Vec2::new(if scroll_row2 { 0.0 } else { row_w }, row_h),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_height(row_h);
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);

                if let Some(ds_act) = draw_dataset_name_button(
                    ui,
                    session,
                    &pal,
                    max_ds_btn_w,
                    is_temporary,
                    !seg_busy && !stroke_active,
                ) {
                    action = Some(ds_act);
                }

                if t_count > 1 {
                    ui.add_space(8.0);
                    draw_playback_controls(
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
                }

                ui.add_space(8.0);
                let ch_box_w = if scroll_row2 {
                    120.0
                } else {
                    (row_end_x - ui.cursor().left()).max(0.0)
                };
                if ch_box_w >= 1.0 {
                    let (_, ch_rect) = ui.allocate_space(Vec2::new(ch_box_w, row_h));
                    let mut ch_ui = ui.new_child(
                        UiBuilder::new()
                            .id_salt("topbar-channels")
                            .max_rect(ch_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    ch_ui.set_clip_rect(ch_rect.intersect(ui.clip_rect()));
                    ch_ui.spacing_mut().item_spacing.x = 0.0;
                    if let Some(ch_act) =
                        show_channels_bar(&mut ch_ui, session, UiSurface::Desktop, active_tab_id)
                    {
                        action = Some(ch_act);
                    }
                }
            },
        );
    });

    action
}

pub(crate) fn build_mouse_readouts(
    painter: &egui::Painter,
    session: &ViewerSession,
    fonts: &ReadoutFonts,
) -> MouseReadout {
    let m = session.manifest();
    let dims = m.dimensions_xyz;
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

    let head_w = measure_text_width(painter, "Mouse", &fonts.bold).ceil() + 1.0;

    let build_axis = |axis: usize, lbl: &'static str, tip: &'static str| -> VoxelAxisReadout {
        let label_w = measure_text_width(painter, lbl, &fonts.label).ceil() + 1.0;
        let max_idx = dims[axis].saturating_sub(1);
        let reserve = integer_reserve(f64::from(max_idx));
        let voxel_w = measure_text_width(painter, &reserve, &fonts.val)
            .max(measure_text_width(painter, "—", &fonts.val))
            .ceil()
            + 1.0;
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
        VoxelAxisReadout {
            label: lbl,
            label_tip: tip,
            label_w,
            voxel_text,
            voxel_w,
        }
    };

    let axes = [
        build_axis(0, "x", "X voxel coordinate"),
        build_axis(1, "y", "Y voxel coordinate"),
        build_axis(2, "z", "Z voxel coordinate"),
    ];

    let mut total_w = head_w + 6.0;
    for (i, ax) in axes.iter().enumerate() {
        if i > 0 {
            total_w += 6.0;
        }
        total_w += ax.label_w + 2.0 + ax.voxel_w;
    }

    MouseReadout {
        head_w,
        axes,
        has_hover_inside: hover_inside.is_some(),
        hovered_label,
        total_w,
    }
}

pub(crate) fn draw_mouse_readouts(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    fonts: &ReadoutFonts,
    row_h: f32,
    mouse: &MouseReadout,
) {
    paint_fixed_slot(
        ui,
        mouse.head_w,
        row_h,
        "Mouse",
        &fonts.bold,
        pal.text_secondary,
        Align2::LEFT_CENTER,
        "Pointer position in the volume",
    );
    ui.add_space(6.0);

    let vox_color = if mouse.has_hover_inside {
        pal.text_primary
    } else {
        pal.text_muted
    };
    for (i, ax) in mouse.axes.iter().enumerate() {
        if i > 0 {
            ui.add_space(6.0);
        }
        paint_fixed_slot(
            ui,
            ax.label_w,
            row_h,
            ax.label,
            &fonts.label,
            pal.text_muted,
            Align2::LEFT_CENTER,
            ax.label_tip,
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
    }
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

    let mut t_slider = cur_t;
    if ui
        .add_enabled_ui(!playing, |ui| {
            show_slider_u32(
                ui,
                &mut t_slider,
                0..=t_count.saturating_sub(1),
                slider_w,
                "Current timepoint",
                "Scrub current timepoint",
            )
        })
        .inner
        .changed()
    {
        session.dispatch(ViewerCommand::SetTimepoint(t_slider));
        session.playback_mut().on_manual_seek(t_slider, now);
    }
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

    let is_rev = session.playback().direction() == PlaybackDirection::Reverse;
    let rev_tip = if is_rev {
        "Reverse playback enabled (click for forward playback)"
    } else {
        "Play timepoints in reverse"
    };
    if toggle_button(
        ui,
        RichText::new("Reverse").size(11.5),
        is_rev,
        Vec2::new(dir_btn_w, 24.0),
        rev_tip,
    )
    .clicked()
    {
        session.playback_mut().toggle_direction(cur_t, now);
    }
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
    let (rect, resp) = allocate_hover_exact_size(ui, Vec2::new(width.max(1.0), height));
    let anchor = match align {
        Align2::RIGHT_CENTER => Pos2::new(rect.right(), rect.center().y),
        Align2::CENTER_CENTER => rect.center(),
        _ => Pos2::new(rect.left(), rect.center().y),
    };
    ui.painter_at(rect)
        .text(anchor, align, text, font.clone(), color);
    if !tooltip.is_empty() {
        with_tooltip(resp, tooltip);
    }
}
