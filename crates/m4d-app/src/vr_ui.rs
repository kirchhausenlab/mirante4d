use crate::channel_ui::show_channel_panel;
use crate::channels_bar::show_channels_bar;
use crate::config::{AppConfig, ThemeMode};
use crate::render_ui::{show_render_tab, show_settings_tab};
use crate::seg_ui::{SegUiAction, show_seg_panel};
use crate::theme::{
    UiPalette, UiSurface, apply_theme, install_fonts, section_heading, semibold_text,
};
use crate::tracks_ui::{TracksUiAction, show_tracks_panel};
use crate::viewer_bar::{TopBarAction, measure_text_width};
use crate::vr_roi_ui::{VrRoiUiAction, draw_vr_rois_tab};
use crate::widgets::{
    emphasized_button, labeled_row, segmented_button, show_slider_u32, toggle_button,
};
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use m4d_video_enc::EncoderBackendKind;
use m4d_viewer::{ChannelSelection, ViewerCommand, ViewerSession};
use m4d_vr::{
    FoveationMode, VrCompression, VrMenuActions, VrPreferences, VrSessionState, VrSliceMode,
    VrStatus,
};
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

pub enum VrDesktopAction {
    None,
    ReturnToDesktop,
    UpdatePrefs(VrPreferences),
}

pub fn draw_vr_desktop_screen(
    ui: &mut egui::Ui,
    status: &VrStatus,
    mut prefs: VrPreferences,
    pal: &UiPalette,
) -> VrDesktopAction {
    let mut action = VrDesktopAction::None;
    let orig_prefs = prefs;

    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.background))
        .show(ui, |ui| {
            let avail_h = ui.available_height();
            let top_pad = ((avail_h - 560.0) * 0.5).max(16.0);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(top_pad);
                    ui.vertical_centered(|ui| {
                        egui::Frame::new()
                            .fill(pal.surface)
                            .stroke(Stroke::new(1.0, pal.border))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(24))
                            .show(ui, |ui| {
                                ui.set_max_width(480.0);
                                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            semibold_text("VR Session", 18.0)
                                                .color(pal.text_primary),
                                        );
                                        ui.add_space(6.0);
                                        let badge_col = match status.state {
                                            VrSessionState::Active => pal.indicator,
                                            VrSessionState::Fault(_) => pal.error,
                                            _ => pal.warn,
                                        };
                                        ui.label(
                                            semibold_text(status.state.label(), 13.0)
                                                .color(badge_col),
                                        );
                                        if let VrSessionState::Fault(ref err) = status.state {
                                            ui.add_space(4.0);
                                            ui.colored_label(pal.error, err);
                                        }

                                        if let Some(ref pairing) = status.pairing {
                                            ui.add_space(14.0);
                                            draw_qr_matrix(ui, &pairing.qr_matrix, 176.0);
                                            ui.add_space(10.0);
                                            ui.label(
                                                RichText::new(&pairing.url)
                                                    .monospace()
                                                    .size(12.5)
                                                    .color(pal.text_primary),
                                            );
                                            ui.add_space(4.0);
                                            ui.label(
                                                RichText::new(format!("PIN  {}", pairing.pin))
                                                    .monospace()
                                                    .size(20.0)
                                                    .strong()
                                                    .color(pal.indicator),
                                            );
                                        }

                                        ui.add_space(14.0);
                                        let enc_lbl = match status.encoder_backend {
                                            EncoderBackendKind::Nvenc => "NVENC",
                                            EncoderBackendKind::VaApi => "VA-API",
                                            EncoderBackendKind::VideoToolbox => "VideoToolbox",
                                            EncoderBackendKind::MediaFoundation => {
                                                "MediaFoundation"
                                            }
                                            EncoderBackendKind::LosslessZstd => "Zstd Lossless",
                                        };
                                        let mode_lbl = if status.passthrough_active {
                                            "AR"
                                        } else {
                                            "VR"
                                        };
                                        ui.label(
                                            RichText::new(format!(
                                                "{mode_lbl}  ·  {enc_lbl}  ·  {}×{}  ·  {:.0} FPS",
                                                status.eye_size[0], status.eye_size[1], status.fps
                                            ))
                                            .monospace()
                                            .size(12.0)
                                            .color(pal.text_secondary),
                                        );
                                    });

                                    ui.add_space(14.0);
                                    ui.separator();
                                    ui.add_space(8.0);

                                    let ar_enabled = matches!(
                                        status.state,
                                        VrSessionState::Pairing | VrSessionState::Inactive
                                    ) || status.supports_ar;
                                    labeled_row(ui, "Passthrough", |ui| {
                                        ui.add_enabled(
                                            ar_enabled,
                                            egui::Checkbox::new(&mut prefs.passthrough, ""),
                                        );
                                    });
                                    labeled_row(ui, "Compression", |ui| {
                                        ui.horizontal(|ui| {
                                            for (mode, lbl) in [
                                                (VrCompression::AutoHardware, "Auto"),
                                                (VrCompression::H264, "H.264"),
                                                (VrCompression::Hevc, "HEVC"),
                                                (VrCompression::LosslessZstd, "Lossless"),
                                            ] {
                                                if segmented_button(
                                                    ui,
                                                    lbl,
                                                    prefs.compression == mode,
                                                    62.0,
                                                )
                                                .clicked()
                                                {
                                                    prefs.compression = mode;
                                                }
                                            }
                                        });
                                    });
                                    labeled_row(ui, "Foveation", |ui| {
                                        ui.horizontal(|ui| {
                                            if segmented_button(
                                                ui,
                                                "Strong",
                                                prefs.foveation == FoveationMode::Strong,
                                                80.0,
                                            )
                                            .clicked()
                                            {
                                                prefs.foveation = FoveationMode::Strong;
                                            }
                                            if segmented_button(
                                                ui,
                                                "Off",
                                                prefs.foveation == FoveationMode::Off,
                                                80.0,
                                            )
                                            .clicked()
                                            {
                                                prefs.foveation = FoveationMode::Off;
                                            }
                                        });
                                    });
                                    labeled_row(ui, "Eye size", |ui| {
                                        ui.horizontal(|ui| {
                                            for sz in [768u32, 1024, 1280, 1536] {
                                                if segmented_button(
                                                    ui,
                                                    &format!("{sz}"),
                                                    prefs.eye_size == sz,
                                                    56.0,
                                                )
                                                .clicked()
                                                {
                                                    prefs.eye_size = sz;
                                                }
                                            }
                                        });
                                    });

                                    ui.add_space(14.0);
                                    ui.vertical_centered(|ui| {
                                        if emphasized_button(
                                            ui,
                                            semibold_text("Return to desktop", 13.5),
                                            Vec2::new(200.0, 34.0),
                                        )
                                        .clicked()
                                        {
                                            action = VrDesktopAction::ReturnToDesktop;
                                        }
                                    });
                                });
                            });
                    });
                });
        });

    if matches!(action, VrDesktopAction::None) && prefs != orig_prefs {
        action = VrDesktopAction::UpdatePrefs(prefs);
    }
    action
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
    let mut pending_clear = ctx.data_mut(|d| d.get_temp::<VrClearConfirm>(confirm_key));
    if actions.return_to_desktop {
        pending_clear = None;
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
                    && let Ok(ch) = session.annotations_mut().copy_seg_channel(ch_id, &name)
                {
                    session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
                        ch.id,
                    )));
                    session.mark_all_dirty();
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
                                let _ = session
                                    .annotations_mut()
                                    .clear_all_labels_for_channel(ch_id);
                                session.mark_all_dirty();
                            }
                            VrClearConfirm::Tracks(ch_id) => {
                                if let Some(tracks) = session.annotations_mut().tracks_mut() {
                                    let _ = tracks.clear_all_tracks(ch_id);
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
                                    let _ = store.clear_unlocked();
                                    session.mark_all_dirty();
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
                    if let Some(seg_act) = show_seg_panel(ui, session, active_drag) {
                        match seg_act {
                            SegUiAction::OpenCopyModal(ch_id) => {
                                if let Some(name) = session
                                    .annotations()
                                    .seg_channels()
                                    .into_iter()
                                    .find(|c| c.id == ch_id)
                                    .map(|c| format!("{} copy", c.name))
                                    && let Ok(ch) =
                                        session.annotations_mut().copy_seg_channel(ch_id, &name)
                                {
                                    session.dispatch(ViewerCommand::SetSelection(
                                        ChannelSelection::Segmentation(ch.id),
                                    ));
                                    session.mark_all_dirty();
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
                            SegUiAction::Error(_) => {}
                        }
                    }
                }
                ChannelSelection::Tracks(_) => {
                    if let Some(TracksUiAction::ConfirmClearAll(ch_id)) =
                        show_tracks_panel(ui, session, UiSurface::Vr)
                    {
                        pending_clear = Some(VrClearConfirm::Tracks(ch_id));
                    }
                }
            },
            VrMenuTab::Rois => {
                if let Some(VrRoiUiAction::ConfirmClearAll) = draw_vr_rois_tab(ui, session, &pal) {
                    pending_clear = Some(VrClearConfirm::Rois);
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
                labeled_row(ui, "Passthrough", |ui| {
                    ui.add_enabled(
                        actions.supports_ar,
                        egui::Checkbox::new(&mut actions.prefs.passthrough, ""),
                    );
                });
                labeled_row(ui, "Compression", |ui| {
                    ui.horizontal(|ui| {
                        for (mode, lbl) in [
                            (VrCompression::AutoHardware, "Auto"),
                            (VrCompression::H264, "H.264"),
                            (VrCompression::Hevc, "HEVC"),
                            (VrCompression::LosslessZstd, "Lossless"),
                        ] {
                            if segmented_button(ui, lbl, actions.prefs.compression == mode, 56.0)
                                .clicked()
                            {
                                actions.prefs.compression = mode;
                            }
                        }
                    });
                });
                labeled_row(ui, "Foveation", |ui| {
                    ui.horizontal(|ui| {
                        if segmented_button(
                            ui,
                            "Strong",
                            actions.prefs.foveation == FoveationMode::Strong,
                            72.0,
                        )
                        .clicked()
                        {
                            actions.prefs.foveation = FoveationMode::Strong;
                        }
                        if segmented_button(
                            ui,
                            "Off",
                            actions.prefs.foveation == FoveationMode::Off,
                            72.0,
                        )
                        .clicked()
                        {
                            actions.prefs.foveation = FoveationMode::Off;
                        }
                    });
                });
                labeled_row(ui, "Eye size", |ui| {
                    ui.horizontal(|ui| {
                        for sz in [768u32, 1024, 1280, 1536] {
                            if segmented_button(
                                ui,
                                &format!("{sz}"),
                                actions.prefs.eye_size == sz,
                                50.0,
                            )
                            .clicked()
                            {
                                actions.prefs.eye_size = sz;
                            }
                        }
                    });
                });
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
}

fn draw_qr_matrix(ui: &mut egui::Ui, matrix: &[Vec<bool>], size_px: f32) {
    let n = matrix.len();
    if n == 0 {
        return;
    }
    let quiet = 2usize;
    let total = n + quiet * 2;
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size_px), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, Color32::WHITE);
    let cell = size_px / (total as f32);
    for (y, row) in matrix.iter().enumerate() {
        for (x, &dark) in row.iter().enumerate() {
            if dark {
                let min = Pos2::new(
                    rect.min.x + ((x + quiet) as f32) * cell,
                    rect.min.y + ((y + quiet) as f32) * cell,
                );
                let max = Pos2::new(min.x + cell + 0.3, min.y + cell + 0.3);
                painter.rect_filled(Rect::from_min_max(min, max), 0.0, Color32::BLACK);
            }
        }
    }
}
