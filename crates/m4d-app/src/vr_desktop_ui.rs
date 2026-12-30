use crate::theme::{UiPalette, semibold_text};
use crate::tooltips::{
    allocate_hover_exact_size, tip_button_min_size, tip_checkbox, tip_checkbox_enabled,
};
use crate::widgets::{emphasized_button, labeled_row_tip, labeled_slider_u32, segmented_button};
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};
use m4d_video_enc::EncoderBackendKind;
use m4d_vr::{FoveationMode, VrCompression, VrPreferences, VrSessionState, VrStatus};

pub enum VrDesktopAction {
    None,
    ReturnToDesktop,
    RetryFault,
    UpdatePrefs(VrPreferences),
}

pub(crate) fn draw_vr_stream_settings(
    ui: &mut egui::Ui,
    prefs: &mut VrPreferences,
    ar_enabled: bool,
    compact: bool,
) {
    let comp_w = if compact { 56.0 } else { 62.0 };
    let fov_w = if compact { 72.0 } else { 80.0 };
    let eye_w = if compact { 50.0 } else { 56.0 };

    let pass_tip = "Enable augmented-reality passthrough when supported by the headset";
    labeled_row_tip(ui, "Passthrough", pass_tip, |ui| {
        tip_checkbox_enabled(ui, ar_enabled, &mut prefs.passthrough, "", pass_tip);
    });
    let comp_tip = "Video compression codec used to stream frames to the headset";
    labeled_row_tip(ui, "Compression", comp_tip, |ui| {
        ui.horizontal(|ui| {
            for (mode, lbl, tip) in [
                (
                    VrCompression::AutoHardware,
                    "Auto",
                    "Automatically select the best hardware video encoder",
                ),
                (
                    VrCompression::H264,
                    "H.264",
                    "Stream using H.264 video encoding",
                ),
                (
                    VrCompression::Hevc,
                    "HEVC",
                    "Stream using HEVC (H.265) video encoding",
                ),
                (
                    VrCompression::LosslessZstd,
                    "Lossless",
                    "Stream lossless Zstd-compressed frames",
                ),
            ] {
                if segmented_button(ui, lbl, prefs.compression == mode, comp_w, tip).clicked() {
                    prefs.compression = mode;
                }
            }
        });
    });
    let bitrate_enabled = prefs.compression != VrCompression::LosslessZstd;
    ui.add_enabled_ui(bitrate_enabled, |ui| {
        let mut mbps = prefs.bitrate_mbps.clamp(8, 120);
        if labeled_slider_u32(
            ui,
            "Bitrate",
            &mut mbps,
            8..=120,
            |v| format!("{v} Mbps"),
            "Target VR video stream bitrate in megabits per second",
        ) {
            prefs.bitrate_mbps = mbps;
        }
    });
    let fov_tip = "Foveated rendering lowers peripheral resolution to boost VR frame rate";
    labeled_row_tip(ui, "Foveation", fov_tip, |ui| {
        ui.horizontal(|ui| {
            if segmented_button(
                ui,
                "Strong",
                prefs.foveation == FoveationMode::Strong,
                fov_w,
                "Enable strong foveated rendering",
            )
            .clicked()
            {
                prefs.foveation = FoveationMode::Strong;
            }
            if segmented_button(
                ui,
                "Off",
                prefs.foveation == FoveationMode::Off,
                fov_w,
                "Disable foveated rendering",
            )
            .clicked()
            {
                prefs.foveation = FoveationMode::Off;
            }
        });
    });
    let eye_tip = "Per-eye render resolution in pixels";
    labeled_row_tip(ui, "Eye size", eye_tip, |ui| {
        ui.horizontal(|ui| {
            for sz in [768u32, 1024, 1280, 1536] {
                let tip = format!("Render each eye at {sz}×{sz} pixels");
                if segmented_button(ui, &format!("{sz}"), prefs.eye_size == sz, eye_w, &tip)
                    .clicked()
                {
                    prefs.eye_size = sz;
                }
            }
        });
    });
    tip_checkbox(
        ui,
        &mut prefs.interactive_scale,
        "75% scale while moving",
        "Temporarily reduce VR render resolution to 75% during rapid headset motion",
    );
}

pub fn draw_vr_desktop_screen(
    ui: &mut egui::Ui,
    status: &VrStatus,
    mut prefs: VrPreferences,
    pal: &UiPalette,
) -> VrDesktopAction {
    let mut action = VrDesktopAction::None;
    let orig_prefs = prefs;
    let is_fault = matches!(status.state, VrSessionState::Fault(_));

    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.background))
        .show(ui, |ui| {
            let avail_h = ui.available_height();
            let top_pad = ((avail_h - 600.0) * 0.5).max(16.0);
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
                                    draw_vr_stream_settings(ui, &mut prefs, ar_enabled, false);

                                    ui.add_space(14.0);
                                    ui.vertical_centered(|ui| {
                                        if is_fault
                                            && tip_button_min_size(
                                                ui,
                                                semibold_text("Retry", 13.5),
                                                Vec2::new(200.0, 32.0),
                                                "Retry starting the VR streaming session",
                                            )
                                            .clicked()
                                        {
                                            action = VrDesktopAction::RetryFault;
                                        }
                                        if is_fault {
                                            ui.add_space(6.0);
                                        }
                                        if emphasized_button(
                                            ui,
                                            semibold_text("Return to desktop", 13.5),
                                            Vec2::new(200.0, 34.0),
                                            "Stop VR session and return to desktop view",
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

fn draw_qr_matrix(ui: &mut egui::Ui, matrix: &[Vec<bool>], size_px: f32) {
    let n = matrix.len();
    if n == 0 {
        return;
    }
    let quiet = 2usize;
    let total = n + quiet * 2;
    let (rect, _) = allocate_hover_exact_size(ui, Vec2::splat(size_px));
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
