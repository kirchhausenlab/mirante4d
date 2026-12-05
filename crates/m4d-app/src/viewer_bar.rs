use crate::config::ThemeMode;
use crate::icons::{Icon, icon_button};
use crate::intensity_window::format_source_value;
use crate::resource_ui::{ResourceViewData, show_resource_popover_button};
use crate::start_ui::format_spacing;
use crate::theme::{UiPalette, UiSurface, semibold_text};
use crate::widgets::srgb_to_color32;
use egui::{CornerRadius, RichText, Sense, Stroke, StrokeKind, Vec2};
use m4d_format::{PhysicalUnit, dataset_physical_extent};
use m4d_viewer::{
    ChannelSelection, FrameReport, LayoutMode, PanelKind, PlaybackDirection, PlaybackPhase,
    ViewerCommand, ViewerSession,
};
use std::time::Instant;

pub enum TopBarAction {
    NewTab,
    OpenAnother,
    CloseTab,
    Quit,
    Screenshot,
    ToggleTheme,
    ShowControlsWindow,
    ShowAboutWindow,
    LoadSegSqlite,
    SaveSegSqlite,
    OpenExportSegTiff,
    LoadTracksSqlite,
    SaveTracksSqlite,
    ImportTracksCsv,
    ExportTracksCsv,
    OpenCopySegModal(u32),
    SelectDynamicTab,
    EnterVr,
}

pub fn show_menu_bar(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    theme: ThemeMode,
    resources: &ResourceViewData,
) -> (Option<TopBarAction>, bool) {
    let mut action = None;
    let mut resource_open = false;
    let pal = UiPalette::from_visuals(ui.visuals());

    ui.horizontal(|ui| {
        ui.set_height(32.0);
        ui.spacing_mut().item_spacing.x = 6.0;

        ui.menu_button("File", |ui| {
            ui.menu_button("Tracks", |ui| {
                if ui.button("Load...").clicked() {
                    action = Some(TopBarAction::LoadTracksSqlite);
                    ui.close();
                }
                if ui.button("Save...").clicked() {
                    action = Some(TopBarAction::SaveTracksSqlite);
                    ui.close();
                }
                ui.separator();
                if ui.button("Import CSV...").clicked() {
                    action = Some(TopBarAction::ImportTracksCsv);
                    ui.close();
                }
                if ui.button("Export CSV...").clicked() {
                    action = Some(TopBarAction::ExportTracksCsv);
                    ui.close();
                }
            });
            ui.menu_button("Segmentation", |ui| {
                if ui.button("Load...").clicked() {
                    action = Some(TopBarAction::LoadSegSqlite);
                    ui.close();
                }
                if ui.button("Save...").clicked() {
                    action = Some(TopBarAction::SaveSegSqlite);
                    ui.close();
                }
                ui.separator();
                if ui.button("Export TIFF...").clicked() {
                    action = Some(TopBarAction::OpenExportSegTiff);
                    ui.close();
                }
            });
            ui.separator();
            if ui.button("Save screenshot...").clicked() {
                action = Some(TopBarAction::Screenshot);
                ui.close();
            }
            if ui.button("New tab").clicked() {
                action = Some(TopBarAction::NewTab);
                ui.close();
            }
            if ui.button("Open another dataset...").clicked() {
                action = Some(TopBarAction::OpenAnother);
                ui.close();
            }
            if ui.button("Close tab").clicked() {
                action = Some(TopBarAction::CloseTab);
                ui.close();
            }
            ui.separator();
            if ui.button("Quit").clicked() {
                action = Some(TopBarAction::Quit);
                ui.close();
            }
        });

        ui.menu_button("Help", |ui| {
            if ui.button("Controls").clicked() {
                action = Some(TopBarAction::ShowControlsWindow);
                ui.close();
            }
            if ui.button("About").clicked() {
                action = Some(TopBarAction::ShowAboutWindow);
                ui.close();
            }
        });

        ui.separator();

        let m = session.manifest();
        let unit = session.state().effective_physical_unit(m);
        let summary_text = if let Some(u) = unit {
            let ext = dataset_physical_extent(m) / u.micrometers_per_unit();
            format!(
                "{}  ·  {}×{}×{} ({:.1}×{:.1}×{:.1} {})  ·  T={}",
                m.dataset_name,
                m.dimensions_xyz[0],
                m.dimensions_xyz[1],
                m.dimensions_xyz[2],
                ext.x,
                ext.y,
                ext.z,
                u.symbol(),
                m.timepoint_count
            )
        } else {
            format!(
                "{}  ·  {}×{}×{}  ·  T={}",
                m.dataset_name,
                m.dimensions_xyz[0],
                m.dimensions_xyz[1],
                m.dimensions_xyz[2],
                m.timepoint_count
            )
        };

        let eff_unit = unit.unwrap_or(PhysicalUnit::Micrometer);
        let ext = dataset_physical_extent(m) / eff_unit.micrometers_per_unit();
        ui.menu_button(
            semibold_text(summary_text, 12.5).color(pal.text_primary),
            |ui| {
                ui.set_min_width(260.0);
                ui.label(semibold_text(&m.dataset_name, 14.0).color(pal.text_primary));
                if !m.dataset_description.trim().is_empty() {
                    ui.add_space(2.0);
                    ui.label(RichText::new(&m.dataset_description).color(pal.text_secondary));
                }
                ui.separator();
                egui::Grid::new("dataset-summary-grid")
                    .num_columns(2)
                    .spacing([12.0, 4.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Voxels").color(pal.text_secondary));
                        ui.label(format!(
                            "{} × {} × {}",
                            m.dimensions_xyz[0], m.dimensions_xyz[1], m.dimensions_xyz[2]
                        ));
                        ui.end_row();

                        if unit.is_some() {
                            ui.label(RichText::new("Extent").color(pal.text_secondary));
                            ui.label(format!(
                                "{:.2} × {:.2} × {:.2} {}",
                                ext.x,
                                ext.y,
                                ext.z,
                                eff_unit.symbol()
                            ));
                            ui.end_row();
                        }

                        ui.label(RichText::new("Spacing").color(pal.text_secondary));
                        ui.label(format_spacing(m.voxel_spacing_micrometers, unit));
                        ui.end_row();

                        ui.label(RichText::new("Timepoints").color(pal.text_secondary));
                        ui.label(m.timepoint_count.to_string());
                        ui.end_row();

                        ui.label(RichText::new("Channels").color(pal.text_secondary));
                        ui.label(m.channels.len().to_string());
                        ui.end_row();
                    });
            },
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (icon, tip) = match theme {
                ThemeMode::Dark => (Icon::Sun, "Switch to light theme"),
                ThemeMode::Light => (Icon::Moon, "Switch to dark theme"),
            };
            if icon_button(ui, icon, 26.0, false, true, tip).clicked() {
                action = Some(TopBarAction::ToggleTheme);
            }
            resource_open = show_resource_popover_button(ui, "viewer-resources", resources, 26.0);
            if ui.button("Reset View").clicked() {
                session.dispatch(ViewerCommand::ResetViewAll);
            }
            if ui.button("Enter VR").clicked() {
                action = Some(TopBarAction::EnterVr);
            }
        });
    });

    (action, resource_open)
}

pub fn show_readouts_bar(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    report: &FrameReport,
    is_cpu_fallback: bool,
    now: Instant,
) {
    let pal = UiPalette::from_visuals(ui.visuals());

    ui.horizontal(|ui| {
        ui.set_height(30.0);
        ui.spacing_mut().item_spacing.x = 5.0;

        let t_count = session.state().timepoint_count;
        let cur_t = session.state().timepoint;
        if t_count > 1 {
            let playing = session.playback().is_playing();
            if icon_button(ui, Icon::SkipBack, 24.0, false, !playing, "Previous frame").clicked() {
                session.dispatch(ViewerCommand::StepTimepoint(-1));
                let next_t = session.state().timepoint;
                session.playback_mut().on_manual_seek(next_t, now);
            }
            let any_visible = session.state().channels.iter().any(|c| c.visible);
            let play_icon = if playing { Icon::Stop } else { Icon::Play };
            let play_tip = if playing { "Stop" } else { "Play" };
            if icon_button(
                ui,
                play_icon,
                24.0,
                playing,
                any_visible || playing,
                play_tip,
            )
            .clicked()
            {
                session.playback_mut().toggle(cur_t, now);
            }
            if icon_button(ui, Icon::SkipForward, 24.0, false, !playing, "Next frame").clicked() {
                session.dispatch(ViewerCommand::StepTimepoint(1));
                let next_t = session.state().timepoint;
                session.playback_mut().on_manual_seek(next_t, now);
            }

            let prev_w = ui.spacing().slider_width;
            ui.spacing_mut().slider_width = 136.0;
            let mut t_slider = cur_t;
            if ui
                .add_enabled(
                    !playing,
                    egui::Slider::new(&mut t_slider, 0..=t_count.saturating_sub(1))
                        .show_value(false),
                )
                .changed()
            {
                session.dispatch(ViewerCommand::SetTimepoint(t_slider));
                session.playback_mut().on_manual_seek(t_slider, now);
            }
            ui.spacing_mut().slider_width = prev_w;

            ui.label(
                RichText::new(format!("{}/{t_count}", cur_t + 1))
                    .monospace()
                    .size(11.5)
                    .color(pal.text_primary),
            );

            let dir_lbl = match session.playback().direction() {
                PlaybackDirection::Forward => "Forward",
                PlaybackDirection::Reverse => "Reverse",
            };
            if ui
                .add(
                    egui::Button::new(RichText::new(dir_lbl).size(11.5))
                        .min_size(Vec2::new(56.0, 22.0)),
                )
                .clicked()
            {
                session.playback_mut().toggle_direction(cur_t, now);
            }

            match report.playback_phase {
                PlaybackPhase::Preparing => {
                    ui.colored_label(pal.warn, "Preparing");
                }
                PlaybackPhase::Delayed => {
                    ui.colored_label(pal.warn, "Delayed");
                }
                PlaybackPhase::Stopped | PlaybackPhase::Advancing => {}
            }
            ui.separator();
        }

        if let Some(h) = session.state().hover.as_ref().filter(|h| h.hit) {
            let unit = session.state().effective_physical_unit(session.manifest());
            let vx = h.voxel_pos.x.floor() as i64;
            let vy = h.voxel_pos.y.floor() as i64;
            let vz = h.voxel_pos.z.floor() as i64;
            let lbl_tag = if vx >= 0 && vy >= 0 && vz >= 0 {
                let lid = session.annotations().sample_visible_label_cached(
                    session.state().timepoint,
                    [vx as u32, vy as u32, vz as u32],
                );
                if lid != 0 {
                    format!("  [{}]", session.annotations().label_display_name(lid))
                } else {
                    String::new()
                }
            } else {
                String::new()
            };
            let coord_text = if let Some(u) = unit {
                let f = 1.0 / u.micrometers_per_unit();
                format!(
                    "XYZ ({vx:>4},{vy:>4},{vz:>4})  ({:>6.2}, {:>6.2}, {:>6.2} {}){lbl_tag}",
                    h.world_pos.x * f,
                    h.world_pos.y * f,
                    h.world_pos.z * f,
                    u.symbol()
                )
            } else {
                format!("XYZ ({vx:>4},{vy:>4},{vz:>4}){lbl_tag}")
            };
            ui.label(
                RichText::new(coord_text)
                    .monospace()
                    .size(11.5)
                    .color(pal.text_primary),
            );
        } else {
            ui.label(
                RichText::new("XYZ (   -,   -,   -)")
                    .monospace()
                    .size(11.5)
                    .color(pal.text_muted),
            );
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if is_cpu_fallback {
                ui.label(
                    RichText::new("CPU fallback")
                        .monospace()
                        .size(11.5)
                        .color(pal.warn),
                );
                ui.separator();
            }
            let total = report.active_brick_count;
            let ready = report.ready_brick_count;
            if total > 0 && ready < total {
                ui.label(
                    RichText::new(format!("Loading {ready}/{total}"))
                        .monospace()
                        .size(11.5)
                        .color(pal.warn),
                );
                ui.separator();
            }
            let layout = session.state().layout;
            let show_3d = layout.shows(PanelKind::Volume3D);
            let mut parts: Vec<String> = Vec::with_capacity(3);
            if show_3d {
                let vol_base = match report.resident_volume_lod {
                    Some(res) => format!("3D:L{} (Res L{})", report.volume_lod, res),
                    None => format!("3D:L{}", report.volume_lod),
                };
                if report.focus_active {
                    parts.push(format!("Focus {vol_base}"));
                } else {
                    parts.push(vol_base);
                }
            }
            let vis_slices: Vec<u32> = [PanelKind::Xy, PanelKind::Xz, PanelKind::Yz]
                .iter()
                .filter(|&&k| layout.shows(k))
                .map(|&k| report.slice_lods[k.index()])
                .collect();
            if vis_slices.len() == 3 {
                parts.push(format!(
                    "2D:L{}/L{}/L{}",
                    vis_slices[0], vis_slices[1], vis_slices[2]
                ));
            } else if let Some(&lod) = vis_slices.first() {
                parts.push(format!("2D:L{lod}"));
            }
            if let Some(seg_lods) = report.seg_label_lods {
                match seg_lods {
                    (Some(l2), Some(l3)) if l2 == l3 => parts.push(format!("Seg:L{l2}")),
                    (Some(l2), Some(l3)) => parts.push(format!("Seg:L{l2}/L{l3}")),
                    (Some(l2), None) => parts.push(format!("Seg:L{l2}")),
                    (None, Some(l3)) => parts.push(format!("Seg:L{l3}")),
                    (None, None) => {}
                }
            }
            let lod_text = parts.join("  ");
            ui.label(RichText::new(lod_text).monospace().size(11.5).color(
                if report.focus_active {
                    pal.indicator
                } else {
                    pal.text_secondary
                },
            ));
            if report.focus_active {
                if ui
                    .add(
                        egui::Button::new(RichText::new("Exit Focus").size(11.5))
                            .min_size(Vec2::new(66.0, 22.0)),
                    )
                    .clicked()
                {
                    session.dispatch(ViewerCommand::SetFocusRoiActive(false));
                }
                ui.separator();
            }
        });
    });
}

pub fn show_channels_bar(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    surface: UiSurface,
) -> Option<TopBarAction> {
    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());

    ui.horizontal(|ui| {
        ui.set_height(32.0);
        ui.spacing_mut().item_spacing.x = 5.0;

        let right_controls_w = if surface == UiSurface::Desktop {
            136.0
        } else {
            0.0
        };
        let scroll_w = (ui.available_width() - right_controls_w).max(120.0);

        ui.allocate_ui_with_layout(
            Vec2::new(scroll_w, 30.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("channels-strip")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            let sel = session.state().selection;
                            let hover_vals = session
                                .state()
                                .hover
                                .as_ref()
                                .filter(|h| h.hit)
                                .map(|h| h.channel_values.clone());

                            let ch_count = session.state().channels.len();
                            for idx in 0..ch_count {
                                let app = session.state().channels[idx];
                                let ch_info = session.manifest().channels[idx].clone();
                                let is_sel = sel == ChannelSelection::Intensity(idx);
                                let live_val = hover_vals
                                    .as_ref()
                                    .and_then(|v| v.get(idx).copied())
                                    .filter(|v| v.is_finite())
                                    .map(|v| {
                                        let src = ch_info.package_to_source(f64::from(v));
                                        format_source_value(&ch_info, src)
                                    });

                                let (clicked, eye_clicked) = draw_channel_pill(
                                    ui,
                                    &pal,
                                    Some(srgb_to_color32(app.color)),
                                    &ch_info.label,
                                    live_val.as_deref(),
                                    is_sel,
                                    app.visible,
                                );
                                if clicked {
                                    session.dispatch(ViewerCommand::SelectChannel(idx));
                                    action = Some(TopBarAction::SelectDynamicTab);
                                }
                                if eye_clicked {
                                    session.dispatch(ViewerCommand::SetChannelVisible {
                                        ch: idx,
                                        visible: !app.visible,
                                    });
                                }
                            }

                            let seg_channels = session.annotations().seg_channels();
                            for sc in &seg_channels {
                                let is_sel = sel == ChannelSelection::Segmentation(sc.id);
                                let dirty = session
                                    .annotations()
                                    .seg()
                                    .is_some_and(|s| s.is_channel_dirty(sc.id));
                                let title = if dirty {
                                    format!("{}*", sc.name)
                                } else {
                                    sc.name.clone()
                                };
                                let (clicked, eye_clicked) = draw_channel_pill(
                                    ui, &pal, None, &title, None, is_sel, sc.visible,
                                );
                                if clicked {
                                    session.annotations_mut().select_seg_channel(sc.id);
                                    session.dispatch(ViewerCommand::SetSelection(
                                        ChannelSelection::Segmentation(sc.id),
                                    ));
                                    action = Some(TopBarAction::SelectDynamicTab);
                                }
                                if eye_clicked {
                                    let _ = session.annotations_mut().set_seg_channel_style(
                                        sc.id,
                                        !sc.visible,
                                        sc.opacity,
                                    );
                                    session.mark_all_dirty();
                                }
                            }

                            let tr_channels = session.annotations().track_channels();
                            for tc in &tr_channels {
                                let is_sel = sel == ChannelSelection::Tracks(tc.id);
                                let dirty = session
                                    .annotations()
                                    .tracks()
                                    .is_some_and(|t| t.is_channel_dirty(tc.id));
                                let title = if dirty {
                                    format!("{}*", tc.name)
                                } else {
                                    tc.name.clone()
                                };
                                let (clicked, eye_clicked) = draw_channel_pill(
                                    ui, &pal, None, &title, None, is_sel, tc.visible,
                                );
                                if clicked {
                                    session.annotations_mut().active_track_channel = Some(tc.id);
                                    session.dispatch(ViewerCommand::SetSelection(
                                        ChannelSelection::Tracks(tc.id),
                                    ));
                                    action = Some(TopBarAction::SelectDynamicTab);
                                }
                                if eye_clicked {
                                    let mut updated = tc.clone();
                                    updated.visible = !updated.visible;
                                    if let Some(tracks) = session.annotations_mut().tracks_mut() {
                                        let _ = tracks.update_channel_style(&updated);
                                    }
                                    session.mark_all_dirty();
                                }
                            }

                            let plus_resp = icon_button(
                                ui,
                                Icon::Plus,
                                24.0,
                                false,
                                true,
                                "Add annotation channel",
                            );
                            let popup_id = ui.make_persistent_id("add-annotation-menu");
                            egui::Popup::menu(&plus_resp).id(popup_id).show(|ui| {
                                ui.set_min_width(185.0);
                                if ui.button("Add segmentation channel").clicked() {
                                    let n = session.annotations().seg_channels().len() + 1;
                                    if let Ok(ch) = session
                                        .annotations_mut()
                                        .create_seg_channel(&format!("Segmentation {n}"))
                                    {
                                        session.dispatch(ViewerCommand::SetSelection(
                                            ChannelSelection::Segmentation(ch.id),
                                        ));
                                        session.mark_all_dirty();
                                        action = Some(TopBarAction::SelectDynamicTab);
                                    }
                                    ui.close();
                                }
                                if ui.button("Add tracks channel").clicked() {
                                    let n = session.annotations().track_channels().len() + 1;
                                    if let Some(tracks) = session.annotations_mut().tracks_mut()
                                        && let Ok(ch) =
                                            tracks.create_channel(&format!("Tracks {n}"))
                                    {
                                        session.annotations_mut().active_track_channel =
                                            Some(ch.id);
                                        session.dispatch(ViewerCommand::SetSelection(
                                            ChannelSelection::Tracks(ch.id),
                                        ));
                                        session.mark_all_dirty();
                                        action = Some(TopBarAction::SelectDynamicTab);
                                    }
                                    ui.close();
                                }
                                let ro_segs: Vec<_> =
                                    seg_channels.iter().filter(|s| s.read_only).collect();
                                if !ro_segs.is_empty() {
                                    ui.separator();
                                    for sc in ro_segs {
                                        if ui.button(format!("Copy {}", sc.name)).clicked() {
                                            action = Some(TopBarAction::OpenCopySegModal(sc.id));
                                            ui.close();
                                        }
                                    }
                                }
                            });
                        });
                    });
            },
        );

        if surface == UiSurface::Desktop {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                let layout = session.state().layout;
                for (mode, lbl) in [
                    (LayoutMode::Yz, "YZ"),
                    (LayoutMode::Xz, "XZ"),
                    (LayoutMode::Xy, "XY"),
                    (LayoutMode::Volume3D, "3D"),
                ] {
                    let active = layout == mode;
                    let btn = egui::Button::new(RichText::new(lbl).size(12.0).color(if active {
                        pal.text_primary
                    } else {
                        pal.text_secondary
                    }))
                    .fill(if active { pal.highlight } else { pal.control })
                    .stroke(Stroke::new(
                        1.0,
                        if active { pal.indicator } else { pal.border },
                    ))
                    .min_size(Vec2::new(29.0, 24.0));
                    if ui.add(btn).clicked() {
                        if active {
                            session.dispatch(ViewerCommand::SetLayout(LayoutMode::FourPanelRight));
                        } else {
                            session.dispatch(ViewerCommand::SetLayout(mode));
                        }
                    }
                }
            });
        }
    });

    action
}

fn draw_channel_pill(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    swatch: Option<egui::Color32>,
    label: &str,
    live_val: Option<&str>,
    selected: bool,
    visible: bool,
) -> (bool, bool) {
    let mut clicked = false;
    let mut eye_clicked = false;
    let bg = if selected { pal.highlight } else { pal.control };
    let border = if selected { pal.indicator } else { pal.border };

    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(3))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                if let Some(col) = swatch {
                    let (sw, sw_resp) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::click());
                    ui.painter().rect_filled(sw, 2.0, col);
                    ui.painter().rect_stroke(
                        sw,
                        2.0,
                        Stroke::new(1.0, pal.border_strong),
                        StrokeKind::Inside,
                    );
                    if sw_resp.clicked() {
                        clicked = true;
                    }
                }
                let txt = if selected {
                    semibold_text(label, 12.0).color(pal.text_primary)
                } else {
                    RichText::new(label).size(12.0).color(if visible {
                        pal.text_primary
                    } else {
                        pal.text_muted
                    })
                };
                if ui
                    .add(egui::Label::new(txt).sense(Sense::click()))
                    .clicked()
                {
                    clicked = true;
                }
                if let Some(val) = live_val {
                    ui.label(
                        RichText::new(val)
                            .monospace()
                            .size(11.0)
                            .color(pal.text_secondary),
                    );
                }
                let eye_icon = if visible { Icon::Eye } else { Icon::EyeOff };
                if icon_button(ui, eye_icon, 19.0, false, true, "Toggle visibility").clicked() {
                    eye_clicked = true;
                }
            });
        });

    (clicked, eye_clicked)
}
