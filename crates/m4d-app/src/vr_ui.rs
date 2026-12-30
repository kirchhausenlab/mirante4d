use crate::channel_ui::show_channel_panel;
use crate::channels_bar::show_channels_bar;
use crate::config::{AppConfig, ThemeMode};
use crate::render_ui::{show_render_tab, show_settings_tab};
use crate::seg_ui::{SegUiAction, show_seg_panel};
use crate::theme::{UiPalette, UiSurface, apply_theme, install_fonts, section_heading};
use crate::tracks_ui::{TracksUiAction, show_tracks_panel};
use crate::viewer_bar::{TopBarAction, measure_text_width};
use crate::vr_desktop_ui::draw_vr_stream_settings;
use crate::vr_roi_ui::{VrRoiUiAction, draw_vr_rois_tab};
use crate::widgets::{segmented_button, show_slider_u32, toggle_button};
use egui::{Align2, CornerRadius, FontId, Pos2, RichText, Stroke, Vec2};
use m4d_viewer::{ChannelSelection, ViewerCommand, ViewerSession};
use m4d_vr::{VrMenuActions, VrSliceMode};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VrMenuTab {
    #[default]
    Channel,
    Rois,
    Render,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VrClearConfirm {
    Seg(u32),
    Tracks(u32),
    Rois,
}

fn confirm_matches_state(
    confirm: Option<VrClearConfirm>,
    tab: VrMenuTab,
    selection: ChannelSelection,
) -> bool {
    match (confirm, tab, selection) {
        (Some(VrClearConfirm::Seg(id)), VrMenuTab::Channel, ChannelSelection::Segmentation(c)) => {
            id == c
        }
        (Some(VrClearConfirm::Tracks(id)), VrMenuTab::Channel, ChannelSelection::Tracks(c)) => {
            id == c
        }
        (Some(VrClearConfirm::Rois), VrMenuTab::Rois, _) => true,
        _ => false,
    }
}

fn draw_vr_menu_tabs(ui: &mut egui::Ui, tab: &mut VrMenuTab, dyn_lbl: &str) {
    let items = [
        (VrMenuTab::Channel, dyn_lbl),
        (VrMenuTab::Rois, "ROIs"),
        (VrMenuTab::Render, "Render"),
        (VrMenuTab::Settings, "Settings"),
    ];
    let n = items.len() as f32;
    let w = ((ui.available_width() - (n - 1.0) * 4.0) / n).max(48.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (t, lbl) in items {
            let active = *tab == t;
            if toggle_button(
                ui,
                RichText::new(lbl).size(12.0),
                active,
                Vec2::new(w, 26.0),
            )
            .clicked()
            {
                *tab = t;
            }
        }
    });
}

pub fn draw_vr_in_headset_menu(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    config: &mut AppConfig,
    tab: &mut VrMenuTab,
    actions: &mut VrMenuActions,
    now: Instant,
) {
    let ctx = ui.ctx().clone();
    let fonts_key = ui.make_persistent_id("vr_fonts_installed");
    let installed = ctx.data_mut(|d| d.get_temp::<bool>(fonts_key).unwrap_or(false));
    if !installed {
        install_fonts(&ctx);
        ctx.data_mut(|d| d.insert_temp(fonts_key, true));
    }
    let theme_key = ui.make_persistent_id("vr_theme_applied");
    let prev_theme = ctx.data_mut(|d| d.get_temp::<ThemeMode>(theme_key));
    if prev_theme != Some(config.theme) {
        apply_theme(&ctx, config.theme);
        ctx.data_mut(|d| d.insert_temp(theme_key, config.theme));
    }
    let mut pal = UiPalette::for_mode(config.theme);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if ui.button("Reset placement").clicked() {
            actions.reset_placement = true;
        }
        let theme_lbl = match config.theme {
            ThemeMode::Dark => "Light",
            ThemeMode::Light => "Dark",
        };
        if ui.button(theme_lbl).clicked() {
            config.theme = match config.theme {
                ThemeMode::Dark => ThemeMode::Light,
                ThemeMode::Light => ThemeMode::Dark,
            };
            apply_theme(&ctx, config.theme);
            ctx.data_mut(|d| d.insert_temp(theme_key, config.theme));
            pal = UiPalette::for_mode(config.theme);
            config.save();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Return to desktop").clicked() {
                actions.return_to_desktop = true;
            }
        });
    });

    let confirm_key = ui.make_persistent_id("vr_clear_confirm");
    let error_key = ui.make_persistent_id("vr_menu_error");
    let mut pending_clear = ctx.data_mut(|d| d.get_temp::<VrClearConfirm>(confirm_key));
    let mut menu_error = ctx.data_mut(|d| d.get_temp::<String>(error_key));
    if actions.return_to_desktop {
        pending_clear = None;
        menu_error = None;
    }

    ui.separator();

    let t_count = session.state().timepoint_count;
    if t_count > 1 {
        let cur_t = session.state().timepoint;
        let playing = session.playback().is_playing();
        let val_font = FontId::monospace(12.0);
        let counter_w =
            measure_text_width(ui.painter(), &format!("{t_count}/{t_count}"), &val_font) + 4.0;
        ui.horizontal(|ui| {
            if ui.button(if playing { "Stop" } else { "Play" }).clicked() {
                session.toggle_playback(now);
            }
            let slider_w =
                (ui.available_width() - counter_w - ui.spacing().item_spacing.x).max(40.0);
            let mut t_display = cur_t + 1;
            if ui
                .add_enabled_ui(!playing, |ui| {
                    show_slider_u32(
                        ui,
                        &mut t_display,
                        1..=t_count,
                        slider_w,
                        "Current timepoint",
                    )
                })
                .inner
                .changed()
            {
                let next_t = t_display.saturating_sub(1);
                session.dispatch(ViewerCommand::SetTimepoint(next_t));
                session.playback_mut().on_manual_seek(next_t, now);
            }
            let (cnt_rect, _) =
                ui.allocate_exact_size(Vec2::new(counter_w, 22.0), egui::Sense::hover());
            ui.painter().text(
                Pos2::new(cnt_rect.right(), cnt_rect.center().y),
                Align2::RIGHT_CENTER,
                format!("{}/{t_count}", cur_t + 1),
                val_font,
                pal.text_primary,
            );
        });
        ui.separator();
    }

    let prev_tab = *tab;
    if let Some(top_act) = show_channels_bar(ui, session, UiSurface::Vr, 0) {
        match top_act {
            TopBarAction::SelectDynamicTab => *tab = VrMenuTab::Channel,
            TopBarAction::OpenCopySegModal(ch_id) => {
                if let Some(name) = session
                    .annotations()
                    .seg_channels()
                    .into_iter()
                    .find(|c| c.id == ch_id)
                    .map(|c| format!("{} copy", c.name))
                {
                    match session.annotations_mut().copy_seg_channel(ch_id, &name) {
                        Ok(ch) => {
                            session.dispatch(ViewerCommand::SetSelection(
                                ChannelSelection::Segmentation(ch.id),
                            ));
                            session.mark_all_dirty();
                        }
                        Err(err) => menu_error = Some(err.to_string()),
                    }
                }
            }
            _ => {}
        }
    }
    ui.separator();

    let dyn_lbl = match session.state().selection {
        ChannelSelection::Intensity(_) => "Channel",
        ChannelSelection::Segmentation(_) => "Seg",
        ChannelSelection::Tracks(_) => "Tracks",
    };
    draw_vr_menu_tabs(ui, tab, dyn_lbl);
    if prev_tab == VrMenuTab::Render
        && *tab != VrMenuTab::Render
        && session.state().focus_roi.draft_bounds.is_some()
    {
        session.dispatch(ViewerCommand::CommitFocusRoiBounds);
    }
    if !confirm_matches_state(pending_clear, *tab, session.state().selection) {
        pending_clear = None;
    }

    if let Some(err_txt) = menu_error.clone() {
        egui::Frame::new()
            .fill(pal.surface)
            .stroke(Stroke::new(1.0, pal.error))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(pal.error, err_txt);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Dismiss").clicked() {
                            menu_error = None;
                        }
                    });
                });
            });
        ui.add_space(4.0);
    }

    if let Some(confirm) = pending_clear {
        egui::Frame::new()
            .fill(pal.surface)
            .stroke(Stroke::new(1.0, pal.warn))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .show(ui, |ui| {
                let prompt = match confirm {
                    VrClearConfirm::Seg(_) => "Clear all labels in this channel?",
                    VrClearConfirm::Tracks(_) => "Clear all tracks in this channel?",
                    VrClearConfirm::Rois => "Clear all unlocked ROIs?",
                };
                ui.colored_label(pal.warn, prompt);
                ui.horizontal(|ui| {
                    if ui.button("Confirm Clear").clicked() {
                        match confirm {
                            VrClearConfirm::Seg(ch_id) => {
                                if let Err(err) = session
                                    .annotations_mut()
                                    .clear_all_labels_for_channel(ch_id)
                                {
                                    menu_error = Some(err.to_string());
                                } else {
                                    session.mark_all_dirty();
                                }
                            }
                            VrClearConfirm::Tracks(ch_id) => {
                                if let Some(tracks) = session.annotations_mut().tracks_mut()
                                    && let Err(err) = tracks.clear_all_tracks(ch_id)
                                {
                                    menu_error = Some(err.to_string());
                                }
                                let ann = session.annotations_mut();
                                if ann.active_track_channel == Some(ch_id) {
                                    ann.active_track_id = None;
                                    ann.hovered_track_id = None;
                                }
                                ann.drag_track_override = None;
                                session.mark_all_dirty();
                            }
                            VrClearConfirm::Rois => {
                                if let Some(store) = session.annotations_mut().rois_mut() {
                                    if let Err(err) = store.clear_unlocked() {
                                        menu_error = Some(err.to_string());
                                    } else {
                                        session.mark_all_dirty();
                                    }
                                }
                            }
                        }
                        pending_clear = None;
                    }
                    if ui.button("Cancel").clicked() {
                        pending_clear = None;
                    }
                });
            });
        ui.add_space(4.0);
    }

    egui::ScrollArea::vertical()
        .max_height(ui.available_height().max(80.0))
        .auto_shrink([false, false])
        .show(ui, |ui| match *tab {
            VrMenuTab::Channel => match session.state().selection {
                ChannelSelection::Intensity(_) => show_channel_panel(ui, session),
                ChannelSelection::Segmentation(_) => {
                    let active_drag = session.annotations().has_active_seg_stroke()
                        || session.annotations().drag_track_override.is_some();
                    if let Some(seg_act) = show_seg_panel(ui, session, active_drag, UiSurface::Vr) {
                        match seg_act {
                            SegUiAction::OpenCopyModal(ch_id) => {
                                if let Some(name) = session
                                    .annotations()
                                    .seg_channels()
                                    .into_iter()
                                    .find(|c| c.id == ch_id)
                                    .map(|c| format!("{} copy", c.name))
                                {
                                    match session.annotations_mut().copy_seg_channel(ch_id, &name) {
                                        Ok(ch) => {
                                            session.dispatch(ViewerCommand::SetSelection(
                                                ChannelSelection::Segmentation(ch.id),
                                            ));
                                            session.mark_all_dirty();
                                        }
                                        Err(err) => menu_error = Some(err.to_string()),
                                    }
                                }
                            }
                            SegUiAction::ConfirmClearAll(ch_id) => {
                                pending_clear = Some(VrClearConfirm::Seg(ch_id));
                            }
                            SegUiAction::MeasureLabel => {
                                session.start_measure_seg_labels(false, false);
                            }
                            SegUiAction::MeasureAllLabels => {
                                session.start_measure_seg_labels(true, false);
                            }
                            SegUiAction::MeasureOverT => {
                                session.start_measure_seg_labels(false, true);
                            }
                            SegUiAction::Error(err) => {
                                menu_error = Some(err);
                            }
                        }
                    }
                }
                ChannelSelection::Tracks(_) => {
                    if let Some(tr_act) = show_tracks_panel(ui, session, UiSurface::Vr) {
                        match tr_act {
                            TracksUiAction::ConfirmClearAll(ch_id) => {
                                pending_clear = Some(VrClearConfirm::Tracks(ch_id));
                            }
                            TracksUiAction::Error(err) => {
                                menu_error = Some(err);
                            }
                            TracksUiAction::OpenImportFromSegModal | TracksUiAction::ImportCsv => {}
                        }
                    }
                }
            },
            VrMenuTab::Rois => {
                if let Some(roi_act) = draw_vr_rois_tab(ui, session, &pal) {
                    match roi_act {
                        VrRoiUiAction::ConfirmClearAll => {
                            pending_clear = Some(VrClearConfirm::Rois);
                        }
                        VrRoiUiAction::Error(err) => {
                            menu_error = Some(err);
                        }
                    }
                }
            }
            VrMenuTab::Render => {
                section_heading(ui, "VR Slice");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for mode in [
                        VrSliceMode::Off,
                        VrSliceMode::ClipAndSlice,
                        VrSliceMode::ClipOnly,
                        VrSliceMode::SliceOnly,
                    ] {
                        if segmented_button(ui, mode.label(), actions.slice_mode == mode, 82.0)
                            .clicked()
                        {
                            actions.slice_mode = mode;
                        }
                    }
                });
                if ui.button("Place slice").clicked() {
                    actions.place_slice = true;
                }
                ui.separator();
                show_render_tab(ui, session, config, UiSurface::Vr, 0);
            }
            VrMenuTab::Settings => {
                section_heading(ui, "VR");
                draw_vr_stream_settings(ui, &mut actions.prefs, actions.supports_ar, true);
                ui.separator();
                show_settings_tab(ui, session, config, now, UiSurface::Vr);
            }
        });

    if !confirm_matches_state(pending_clear, *tab, session.state().selection) {
        pending_clear = None;
    }
    if let Some(confirm) = pending_clear {
        ctx.data_mut(|d| d.insert_temp(confirm_key, confirm));
    } else {
        ctx.data_mut(|d| d.remove::<VrClearConfirm>(confirm_key));
    }
    if let Some(err) = menu_error {
        ctx.data_mut(|d| d.insert_temp(error_key, err));
    } else {
        ctx.data_mut(|d| d.remove::<String>(error_key));
    }
}
