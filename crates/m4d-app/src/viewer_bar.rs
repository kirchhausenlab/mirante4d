use crate::config::ThemeMode;
use crate::icons::{Icon, icon_button};
use crate::intensity_window::format_compact_number;
use crate::resource_ui::{ResourceViewData, show_resource_popover_button};
use crate::start_ui::format_spacing;
use crate::theme::{UiPalette, semibold_family, semibold_text};
use egui::{Align, FontId, Layout, Pos2, Rect, RichText, UiBuilder, Vec2};
use m4d_format::{PhysicalUnit, dataset_physical_extent};
use m4d_viewer::{ChannelSelection, ViewerCommand, ViewerSession};

pub enum TopBarAction {
    NewTab,
    OpenAnother,
    CloseTab,
    Quit,
    Screenshot,
    ToggleTheme,
    ShowControlsWindow,
    ShowAboutWindow,
    Undo,
    Redo,
    LoadSegSqlite,
    SaveSegSqlite,
    SaveSegSqliteAs,
    OpenExportSegTiff,
    LoadTracksSqlite,
    SaveTracksSqlite,
    SaveTracksSqliteAs,
    ImportTracksCsv,
    ExportTracksCsv,
    OpenCopySegModal(u32),
    SelectDynamicTab,
    EnterVr,
    SaveTempDataset,
}

pub(crate) fn truncate_to_width(
    painter: &egui::Painter,
    text: &str,
    font: &FontId,
    max_width: f32,
) -> (String, bool) {
    let full_w = painter
        .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE)
        .size()
        .x;
    if full_w <= max_width + 0.5 {
        return (text.to_string(), false);
    }
    let ellipsis = "…";
    let ellipsis_w = painter
        .layout_no_wrap(ellipsis.to_string(), font.clone(), egui::Color32::WHITE)
        .size()
        .x;
    if max_width <= ellipsis_w {
        return (ellipsis.to_string(), true);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut lo = 0usize;
    let mut hi = chars.len();
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate: String = chars[..mid].iter().collect();
        let w = painter
            .layout_no_wrap(
                format!("{candidate}{ellipsis}"),
                font.clone(),
                egui::Color32::WHITE,
            )
            .size()
            .x;
        if w <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let prefix: String = chars[..lo].iter().collect();
    (format!("{prefix}{ellipsis}"), true)
}

pub(crate) fn measure_text_width(painter: &egui::Painter, text: &str, font: &FontId) -> f32 {
    painter
        .layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE)
        .size()
        .x
}

pub fn show_menu_bar(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    theme: ThemeMode,
    resources: &ResourceViewData,
    is_temporary: bool,
) -> (Option<TopBarAction>, bool) {
    let mut action = None;
    let mut resource_open = false;
    let pal = UiPalette::from_visuals(ui.visuals());

    let row_w = ui.available_width().max(240.0);
    let row_h = 30.0;
    let (_, row_rect) = ui.allocate_space(Vec2::new(row_w, row_h));

    let seg_busy = session.annotations().is_seg_job_running();
    let stroke_active = session.annotations().has_active_seg_stroke();
    let has_seg_channels = !session.annotations().seg_channels().is_empty();
    let has_track_channels = !session.annotations().track_channels().is_empty();
    let has_active_seg = session.annotations().active_seg_channel.is_some();
    let has_active_track = session.annotations().active_track_channel.is_some();
    let (can_undo, can_redo) = match session.state().selection {
        ChannelSelection::Tracks(_) => session
            .annotations()
            .tracks()
            .map(|t| (t.can_undo(), t.can_redo()))
            .unwrap_or((false, false)),
        _ => session
            .annotations()
            .seg()
            .map(|s| (s.undo_history().can_undo(), s.undo_history().can_redo()))
            .unwrap_or((false, false)),
    };

    let left_resp = ui.scope_builder(
        UiBuilder::new()
            .max_rect(row_rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.spacing_mut().interact_size.y = 26.0;

            ui.menu_button("File", |ui| {
                ui.set_min_width(176.0);
                ui.menu_button("Tracks", |ui| {
                    ui.set_min_width(148.0);
                    if ui
                        .add_enabled(!seg_busy, egui::Button::new("Load..."))
                        .on_hover_text("Open saved tracks")
                        .clicked()
                    {
                        action = Some(TopBarAction::LoadTracksSqlite);
                        ui.close();
                    }
                    if ui
                        .add_enabled(has_track_channels && !seg_busy, egui::Button::new("Save"))
                        .on_hover_text("Save tracks changes")
                        .clicked()
                    {
                        action = Some(TopBarAction::SaveTracksSqlite);
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            has_track_channels && !seg_busy,
                            egui::Button::new("Save as..."),
                        )
                        .on_hover_text("Save tracks to a new file")
                        .clicked()
                    {
                        action = Some(TopBarAction::SaveTracksSqliteAs);
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(!seg_busy, egui::Button::new("Import CSV..."))
                        .on_hover_text("Import tracks from CSV")
                        .clicked()
                    {
                        action = Some(TopBarAction::ImportTracksCsv);
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            has_active_track && !seg_busy,
                            egui::Button::new("Export CSV..."),
                        )
                        .on_hover_text("Export active tracks channel as CSV")
                        .clicked()
                    {
                        action = Some(TopBarAction::ExportTracksCsv);
                        ui.close();
                    }
                });
                ui.menu_button("Segmentation", |ui| {
                    ui.set_min_width(148.0);
                    if ui
                        .add_enabled(!seg_busy, egui::Button::new("Load..."))
                        .on_hover_text("Open a saved segmentation")
                        .clicked()
                    {
                        action = Some(TopBarAction::LoadSegSqlite);
                        ui.close();
                    }
                    if ui
                        .add_enabled(has_seg_channels && !seg_busy, egui::Button::new("Save"))
                        .on_hover_text("Save segmentation changes")
                        .clicked()
                    {
                        action = Some(TopBarAction::SaveSegSqlite);
                        ui.close();
                    }
                    if ui
                        .add_enabled(
                            has_seg_channels && !seg_busy,
                            egui::Button::new("Save as..."),
                        )
                        .on_hover_text("Save segmentation to a new file")
                        .clicked()
                    {
                        action = Some(TopBarAction::SaveSegSqliteAs);
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            has_active_seg && !seg_busy,
                            egui::Button::new("Export TIFF..."),
                        )
                        .on_hover_text("Export active segmentation as TIFF")
                        .clicked()
                    {
                        action = Some(TopBarAction::OpenExportSegTiff);
                        ui.close();
                    }
                });
                ui.separator();
                if is_temporary
                    && ui
                        .add_enabled(
                            !seg_busy && !stroke_active,
                            egui::Button::new("Save dataset as..."),
                        )
                        .on_hover_text("Save temporary dataset to a folder")
                        .clicked()
                {
                    action = Some(TopBarAction::SaveTempDataset);
                    ui.close();
                }
                if ui
                    .button("Save screenshot...")
                    .on_hover_text("Save active panel as PNG")
                    .clicked()
                {
                    action = Some(TopBarAction::Screenshot);
                    ui.close();
                }
                if ui
                    .button("New tab")
                    .on_hover_text("Open a new tab (Ctrl+T)")
                    .clicked()
                {
                    action = Some(TopBarAction::NewTab);
                    ui.close();
                }
                if ui
                    .button("Open another dataset...")
                    .on_hover_text("Open a dataset in a new tab")
                    .clicked()
                {
                    action = Some(TopBarAction::OpenAnother);
                    ui.close();
                }
                if ui
                    .button("Close tab")
                    .on_hover_text("Close current tab (Ctrl+W)")
                    .clicked()
                {
                    action = Some(TopBarAction::CloseTab);
                    ui.close();
                }
                ui.separator();
                if ui.button("Quit").on_hover_text("Close Mirante4D").clicked() {
                    action = Some(TopBarAction::Quit);
                    ui.close();
                }
            });

            ui.menu_button("Edit", |ui| {
                ui.set_min_width(168.0);
                if ui
                    .add_enabled(
                        can_undo && !stroke_active,
                        egui::Button::new("Undo").shortcut_text("Ctrl+Z"),
                    )
                    .on_hover_text("Undo last annotation edit")
                    .clicked()
                {
                    action = Some(TopBarAction::Undo);
                    ui.close();
                }
                if ui
                    .add_enabled(
                        can_redo && !stroke_active,
                        egui::Button::new("Redo").shortcut_text("Ctrl+Shift+Z"),
                    )
                    .on_hover_text("Redo undone annotation edit")
                    .clicked()
                {
                    action = Some(TopBarAction::Redo);
                    ui.close();
                }
            });

            ui.menu_button("Help", |ui| {
                ui.set_min_width(132.0);
                if ui
                    .button("Controls")
                    .on_hover_text("Show mouse, keyboard, and VR controls")
                    .clicked()
                {
                    action = Some(TopBarAction::ShowControlsWindow);
                    ui.close();
                }
                if ui
                    .button("About")
                    .on_hover_text("About Mirante4D")
                    .clicked()
                {
                    action = Some(TopBarAction::ShowAboutWindow);
                    ui.close();
                }
            });
        },
    );

    let right_resp = ui.scope_builder(
        UiBuilder::new()
            .max_rect(row_rect)
            .layout(Layout::right_to_left(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            ui.spacing_mut().interact_size.y = 26.0;
            let (icon, tip) = match theme {
                ThemeMode::Dark => (Icon::Sun, "Switch to light theme"),
                ThemeMode::Light => (Icon::Moon, "Switch to dark theme"),
            };
            if icon_button(ui, icon, 26.0, false, true, tip).clicked() {
                action = Some(TopBarAction::ToggleTheme);
            }
            resource_open = show_resource_popover_button(ui, "viewer-resources", resources, 26.0);
            if ui
                .add(egui::Button::new("Reset View").min_size(Vec2::new(0.0, 26.0)))
                .on_hover_text("Restore starting camera and slice views")
                .clicked()
            {
                session.dispatch(ViewerCommand::ResetViewAll);
            }
            if ui
                .add(egui::Button::new("Enter VR").min_size(Vec2::new(0.0, 26.0)))
                .on_hover_text("Connect a VR/AR headset")
                .clicked()
            {
                action = Some(TopBarAction::EnterVr);
            }
        },
    );

    let center_left = left_resp.response.rect.right() + 12.0;
    let center_right = right_resp.response.rect.left() - 12.0;
    let center_avail = (center_right - center_left).max(0.0);
    if center_avail >= 48.0
        && let Some(summary_act) = draw_centered_dataset_summary(
            ui,
            session,
            &pal,
            row_rect,
            center_left,
            center_right,
            is_temporary,
            !seg_busy && !stroke_active,
        )
    {
        action = Some(summary_act);
    }

    (action, resource_open)
}

#[allow(clippy::too_many_arguments)]
fn draw_centered_dataset_summary(
    ui: &mut egui::Ui,
    session: &ViewerSession,
    pal: &UiPalette,
    row_rect: Rect,
    center_left: f32,
    center_right: f32,
    is_temporary: bool,
    can_save_dataset: bool,
) -> Option<TopBarAction> {
    let m = session.manifest();
    let unit = session.state().effective_physical_unit(m);
    let eff_unit = unit.unwrap_or(PhysicalUnit::Micrometer);
    let ext = dataset_physical_extent(m) / eff_unit.micrometers_per_unit();
    let avail = (center_right - center_left).max(0.0);

    let name_font = FontId::new(12.5, semibold_family());
    let fact_font = FontId::proportional(12.0);
    let painter = ui.painter();

    let axis_facts: Vec<(String, String, Option<String>)> = [
        ("X", m.dimensions_xyz[0], ext.x),
        ("Y", m.dimensions_xyz[1], ext.y),
        ("Z", m.dimensions_xyz[2], ext.z),
    ]
    .into_iter()
    .map(|(axis, vox, phys)| {
        let phys_str =
            unit.map(|u| format!("({} {})", format_compact_number(phys, None), u.symbol()));
        (axis.to_string(), vox.to_string(), phys_str)
    })
    .collect();
    let t_fact = (m.timepoint_count > 1).then(|| m.timepoint_count.to_string());

    let full_facts_w: f32 = {
        let mut w = 0.0f32;
        for (i, (axis, vox, phys)) in axis_facts.iter().enumerate() {
            if i > 0 {
                w += 10.0;
            }
            w += measure_text_width(painter, axis, &fact_font) + 3.0;
            w += measure_text_width(painter, vox, &fact_font);
            if let Some(ps) = phys {
                w += 3.0 + measure_text_width(painter, ps, &fact_font);
            }
        }
        if let Some(ref tf) = t_fact {
            w += 10.0
                + measure_text_width(painter, "T", &fact_font)
                + 3.0
                + measure_text_width(painter, tf, &fact_font);
        }
        w
    };

    let compact_facts_str = if let Some(ref tf) = t_fact {
        format!(
            "{}×{}×{}  ·  T {}",
            m.dimensions_xyz[0], m.dimensions_xyz[1], m.dimensions_xyz[2], tf
        )
    } else {
        format!(
            "{}×{}×{}",
            m.dimensions_xyz[0], m.dimensions_xyz[1], m.dimensions_xyz[2]
        )
    };
    let compact_facts_w = measure_text_width(painter, &compact_facts_str, &fact_font);

    let btn_chrome_w = 18.0;
    let suffix = if is_temporary { " (Temp)" } else { "" };
    let suffix_w = if is_temporary {
        measure_text_width(painter, suffix, &name_font)
    } else {
        0.0
    };
    let natural_name_w = measure_text_width(painter, &m.dataset_name, &name_font) + suffix_w;
    let natural_btn_w = (natural_name_w + btn_chrome_w).min(260.0);

    #[derive(Clone, Copy)]
    enum FactsDisplay {
        Full,
        Compact,
        None,
    }

    let (facts_mode, btn_max_text_w) = if natural_btn_w + 10.0 + full_facts_w <= avail {
        (
            FactsDisplay::Full,
            (natural_btn_w - btn_chrome_w - suffix_w).max(16.0),
        )
    } else if natural_btn_w + 10.0 + compact_facts_w <= avail {
        (
            FactsDisplay::Compact,
            (natural_btn_w - btn_chrome_w - suffix_w).max(16.0),
        )
    } else {
        let clamped_btn_w = natural_btn_w.min(avail);
        (
            FactsDisplay::None,
            (clamped_btn_w - btn_chrome_w - suffix_w).max(16.0),
        )
    };

    let (display_name, _) = truncate_to_width(painter, &m.dataset_name, &name_font, btn_max_text_w);
    let btn_text = format!("{display_name}{suffix}");
    let actual_btn_w = measure_text_width(painter, &btn_text, &name_font) + btn_chrome_w;
    let actual_total_w = match facts_mode {
        FactsDisplay::Full => actual_btn_w + 10.0 + full_facts_w,
        FactsDisplay::Compact => actual_btn_w + 10.0 + compact_facts_w,
        FactsDisplay::None => actual_btn_w,
    }
    .min(avail);

    let start_x = (row_rect.center().x - actual_total_w * 0.5).clamp(
        center_left,
        (center_right - actual_total_w).max(center_left),
    );
    let summary_rect = Rect::from_min_max(
        Pos2::new(start_x, row_rect.top()),
        Pos2::new(
            (start_x + actual_total_w + 2.0).min(center_right),
            row_rect.bottom(),
        ),
    );

    let mut action = None;
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(summary_rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.spacing_mut().interact_size.y = 26.0;

            let menu_resp = ui.menu_button(
                semibold_text(&btn_text, 12.5).color(pal.text_primary),
                |ui| {
                    ui.set_min_width(280.0);
                    ui.set_max_width(420.0);
                    ui.label(semibold_text(&m.dataset_name, 14.0).color(pal.text_primary));
                    if !m.dataset_description.trim().is_empty() {
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical()
                            .max_height(160.0)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(m.dataset_description.trim())
                                            .color(pal.text_secondary),
                                    )
                                    .wrap(),
                                );
                            });
                    }
                    ui.separator();
                    egui::Grid::new("dataset-summary-grid")
                        .num_columns(2)
                        .spacing([14.0, 4.0])
                        .show(ui, |ui| {
                            if is_temporary {
                                ui.label(RichText::new("Storage").color(pal.text_secondary));
                                ui.colored_label(pal.warn, "Temporary");
                                ui.end_row();
                            }

                            ui.label(RichText::new("Voxels").color(pal.text_secondary));
                            ui.label(format!(
                                "{} × {} × {}",
                                m.dimensions_xyz[0], m.dimensions_xyz[1], m.dimensions_xyz[2]
                            ));
                            ui.end_row();

                            if unit.is_some() {
                                ui.label(RichText::new("Extent").color(pal.text_secondary));
                                ui.label(format!(
                                    "{} × {} × {} {}",
                                    format_compact_number(ext.x, None),
                                    format_compact_number(ext.y, None),
                                    format_compact_number(ext.z, None),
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

                            ui.label(RichText::new("LOD levels").color(pal.text_secondary));
                            ui.label(m.levels.len().to_string());
                            ui.end_row();
                        });
                    if is_temporary {
                        ui.separator();
                        if ui
                            .add_enabled(can_save_dataset, egui::Button::new("Save dataset..."))
                            .clicked()
                        {
                            action = Some(TopBarAction::SaveTempDataset);
                            ui.close();
                        }
                    }
                },
            );
            menu_resp
                .response
                .on_hover_text(format!("Dataset details: {}", m.dataset_name));

            match facts_mode {
                FactsDisplay::Full => {
                    ui.add_space(10.0);
                    for (i, (axis, vox, phys)) in axis_facts.iter().enumerate() {
                        if i > 0 {
                            ui.add_space(10.0);
                        }
                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            axis,
                            0.0,
                            egui::TextFormat::simple(fact_font.clone(), pal.text_muted),
                        );
                        job.append(
                            &format!(" {vox}"),
                            0.0,
                            egui::TextFormat::simple(fact_font.clone(), pal.text_primary),
                        );
                        if let Some(ps) = phys {
                            job.append(
                                &format!(" {ps}"),
                                0.0,
                                egui::TextFormat::simple(fact_font.clone(), pal.text_secondary),
                            );
                        }
                        ui.label(job)
                            .on_hover_text("Dataset size in voxels and physical units");
                    }
                    if let Some(ref tf) = t_fact {
                        ui.add_space(10.0);
                        let mut job = egui::text::LayoutJob::default();
                        job.append(
                            "T",
                            0.0,
                            egui::TextFormat::simple(fact_font.clone(), pal.text_muted),
                        );
                        job.append(
                            &format!(" {tf}"),
                            0.0,
                            egui::TextFormat::simple(fact_font.clone(), pal.text_primary),
                        );
                        ui.label(job).on_hover_text("Number of timepoints");
                    }
                }
                FactsDisplay::Compact => {
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(&compact_facts_str)
                            .size(12.0)
                            .color(pal.text_secondary),
                    )
                    .on_hover_text("Dataset dimensions");
                }
                FactsDisplay::None => {}
            }
        },
    );
    action
}
