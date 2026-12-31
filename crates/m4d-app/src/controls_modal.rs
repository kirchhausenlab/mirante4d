use crate::modals::ControlsTab;
use crate::theme::{UiPalette, section_heading, semibold_text};
use crate::widgets::segmented_button;
use egui::{CornerRadius, RichText, Stroke};

pub(crate) fn show_controls_window(
    ctx: &egui::Context,
    open: &mut bool,
    tab: &mut ControlsTab,
    enabled: bool,
) {
    egui::Window::new("Controls")
        .open(open)
        .order(egui::Order::Middle)
        .enabled(enabled)
        .collapsible(false)
        .resizable(true)
        .default_width(460.0)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .show(ctx, |ui| {
            let pal = UiPalette::from_visuals(ui.visuals());
            let half_w = ((ui.available_width() - 4.0) * 0.5).max(100.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if segmented_button(
                    ui,
                    "Desktop",
                    *tab == ControlsTab::Desktop,
                    half_w,
                    "Show desktop keyboard and mouse controls",
                )
                .clicked()
                {
                    *tab = ControlsTab::Desktop;
                }
                if segmented_button(
                    ui,
                    "Virtual Reality",
                    *tab == ControlsTab::VirtualReality,
                    half_w,
                    "Show VR headset and controller controls",
                )
                .clicked()
                {
                    *tab = ControlsTab::VirtualReality;
                }
            });
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height(460.0)
                .auto_shrink([false, true])
                .show(ui, |ui| match *tab {
                    ControlsTab::Desktop => {
                        let sections: [(&str, &[(&str, &str)]); 3] = [
                            (
                                "Navigation (2D & 3D)",
                                &[
                                    ("Left-drag", "Pan view"),
                                    ("Shift + Left-drag", "Rotate view (yaw / pitch)"),
                                    ("Z / C", "Roll view"),
                                    ("W / S, A / D, Q / E", "Move view (Shift for faster)"),
                                    ("Wheel / Shift + Wheel", "Step depth / fast"),
                                    ("Ctrl + Wheel", "Zoom in / out"),
                                ],
                            ),
                            (
                                "ROIs & Annotations",
                                &[
                                    ("Left-click", "Select ROI / track, or dismiss"),
                                    (
                                        "Right-click / drag",
                                        "Draw ROI, paint, erase, track, Focus box",
                                    ),
                                    (
                                        "Ctrl + Right-drag",
                                        "Edit ROI / Focus handles & rotate (Shift 15°)",
                                    ),
                                    ("T", "Add active ROI to Manager"),
                                    ("M", "Measure active ROI or label"),
                                    ("K", "Plot active Line profile"),
                                    ("PageUp / PageDown", "Cycle ROIs, labels, or objects"),
                                    ("Ctrl + Z / Ctrl + Shift + Z", "Undo / Redo"),
                                    ("Esc", "Cancel edit, close window, or Hand"),
                                ],
                            ),
                            (
                                "General",
                                &[
                                    ("Space", "Play / Stop"),
                                    ("← / →", "Previous / next timepoint"),
                                    ("1 – 8", "Select channel"),
                                    ("Enter", "Apply Focus box"),
                                    ("Ctrl + T / Ctrl + W", "New / close tab"),
                                ],
                            ),
                        ];
                        draw_controls_sections(ui, &pal, "desktop-controls", &sections);
                    }
                    ControlsTab::VirtualReality => {
                        let sections: [(&str, &[(&str, &str)]); 3] = [
                            (
                                "Volume & Slice",
                                &[
                                    ("Both Triggers", "Grab, rotate, and scale dataset"),
                                    ("Right Grip (slice active)", "Reposition 6-DoF slice plane"),
                                    ("Right Stick ↑ / ↓", "Nudge slice depth or cycle labels"),
                                    ("Right Stick ← / →", "Step timepoint"),
                                    ("Left Grip", "Cancel active grab, edit, or pin"),
                                ],
                            ),
                            (
                                "ROIs & Annotations",
                                &[
                                    (
                                        "Right Trigger (tool active)",
                                        "Paint, erase, fill, morph, pick, track, or ROI",
                                    ),
                                    ("Right Trigger on handle", "Resize ROI or line thickness"),
                                    ("Right Grip / near + Trigger", "Show and spin ROI rings"),
                                    ("Right A / B", "Undo / Redo"),
                                ],
                            ),
                            (
                                "Menu",
                                &[
                                    ("Left X / Y", "Toggle in-headset wrist menu"),
                                    ("Right Laser + Trigger", "Interact with menu controls"),
                                    ("Right Stick (on menu)", "Scroll menu"),
                                ],
                            ),
                        ];
                        draw_controls_sections(ui, &pal, "vr-controls", &sections);
                    }
                });
        });
}

fn draw_controls_sections(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    id_prefix: &str,
    sections: &[(&str, &[(&str, &str)])],
) {
    for (idx, (heading, rows)) in sections.iter().enumerate() {
        if idx > 0 {
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
        }
        section_heading(ui, heading);
        ui.add_space(4.0);
        egui::Grid::new((id_prefix, idx))
            .num_columns(2)
            .spacing([16.0, 5.0])
            .show(ui, |ui| {
                for (k, v) in *rows {
                    egui::Frame::new()
                        .fill(pal.control)
                        .stroke(Stroke::new(1.0, pal.border))
                        .corner_radius(CornerRadius::same(3))
                        .inner_margin(egui::Margin::symmetric(6, 2))
                        .show(ui, |ui| {
                            ui.label(semibold_text(*k, 11.5).color(pal.text_primary));
                        });
                    ui.label(RichText::new(*v).size(12.5).color(pal.text_secondary));
                    ui.end_row();
                }
            });
    }
}
