use crate::channels_bar::show_channels_bar;
use crate::intensity_window::format_compact_number;
use crate::lod_readouts::{build_lod_summary, draw_stable_lod_readouts};
use crate::readouts_bar::{draw_bar_divider, readout_fonts};
use crate::start_ui::format_spacing;
use crate::theme::{UiPalette, UiSurface, semibold_family, semibold_text};
use crate::viewer_menus::draw_left_menus;
use egui::{Align, FontId, Layout, Pos2, Rect, RichText, Stroke, UiBuilder, Vec2};
use m4d_format::{PhysicalUnit, dataset_physical_extent};
use m4d_viewer::{FrameReport, LayoutMode, PanelKind, ViewerCommand, ViewerSession};

pub enum TopBarAction {
    Quit,
    Screenshot,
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
    LoadRoisSqlite,
    SaveRoisSqlite,
    SaveRoisSqliteAs,
    ImportFijiRois,
    ExportFijiRois,
    Measure,
    MeasureAll,
    MeasureOverT,
    PlotProfile,
    MeasureSegLabel,
    MeasureAllSegLabels,
    ToggleRoiManager,
    ToggleRoiResults,
    OpenSetMeasurements,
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
    report: &FrameReport,
    active_tab_id: u64,
    is_temporary: bool,
) -> Option<TopBarAction> {
    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());
    let fonts = readout_fonts();

    let row_w = ui.available_width().max(240.0);
    let row_h = 30.0;
    let btn_h = 26.0;
    let (_, row_rect) = ui.allocate_space(Vec2::new(row_w, row_h));

    let seg_busy = session.annotations().is_seg_job_running();
    let stroke_active = session.annotations().has_active_seg_stroke();
    let any_visible = session.state().channels.iter().any(|c| c.visible);
    let lods = build_lod_summary(ui.painter(), session, report, any_visible, &fonts, &pal);

    let mut right_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("topbar-right")
            .max_rect(row_rect)
            .layout(Layout::right_to_left(Align::Center)),
    );
    right_ui.set_clip_rect(row_rect.intersect(ui.clip_rect()));
    right_ui.spacing_mut().item_spacing.x = 5.0;
    right_ui.spacing_mut().interact_size.y = btn_h;

    if right_ui
        .add(egui::Button::new("Enter VR").min_size(Vec2::new(0.0, btn_h)))
        .on_hover_text("Connect a VR/AR headset")
        .clicked()
    {
        action = Some(TopBarAction::EnterVr);
    }
    if right_ui
        .add(egui::Button::new("Reset View").min_size(Vec2::new(0.0, btn_h)))
        .on_hover_text("Restore starting camera and slice views")
        .clicked()
    {
        session.dispatch(ViewerCommand::ResetViewAll);
    }

    let layout = session.state().layout;
    for (i, (mode, kind, lbl)) in [
        (LayoutMode::Yz, PanelKind::Yz, "YZ"),
        (LayoutMode::Xz, PanelKind::Xz, "XZ"),
        (LayoutMode::Xy, PanelKind::Xy, "XY"),
        (LayoutMode::Volume3D, PanelKind::Volume3D, "3D"),
    ]
    .into_iter()
    .enumerate()
    {
        if i > 0 {
            right_ui.spacing_mut().item_spacing.x = 4.0;
        }
        let active = layout == mode;
        let tip = if active {
            "Restore multi-panel layout".to_string()
        } else {
            format!("Show {lbl} alone")
        };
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
        .min_size(Vec2::new(30.0, btn_h));
        if right_ui.add(btn).on_hover_text(tip).clicked() {
            if active {
                session.dispatch(ViewerCommand::ToggleMaximizePanel(kind));
            } else {
                session.dispatch(ViewerCommand::SetLayout(mode));
            }
        }
    }
    right_ui.spacing_mut().item_spacing.x = 0.0;
    draw_bar_divider(&mut right_ui, row_h, pal.border);

    let (_, lod_rect) = right_ui.allocate_space(Vec2::new(lods.lod_reserved_w.ceil(), row_h));
    let mut lod_ui = right_ui.new_child(
        UiBuilder::new()
            .id_salt("topbar-lod")
            .max_rect(lod_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    lod_ui.set_clip_rect(lod_rect.intersect(right_ui.clip_rect()));
    lod_ui.spacing_mut().item_spacing.x = 0.0;
    draw_stable_lod_readouts(&mut lod_ui, &lods, report, &pal, &fonts, row_h);

    let right_left_x = right_ui.min_rect().left().max(row_rect.left());

    let left_clip_rect =
        Rect::from_min_max(row_rect.min, Pos2::new(right_left_x, row_rect.bottom()));
    let mut left_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("topbar-left")
            .max_rect(left_clip_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left_ui.set_clip_rect(left_clip_rect.intersect(ui.clip_rect()));
    left_ui.spacing_mut().item_spacing.x = 5.0;
    left_ui.spacing_mut().interact_size.y = btn_h;

    draw_left_menus(&mut left_ui, session, is_temporary, &mut action);
    left_ui.spacing_mut().item_spacing.x = 0.0;
    draw_bar_divider(&mut left_ui, row_h, pal.border);
    left_ui.spacing_mut().item_spacing.x = 5.0;

    let max_ds_btn_w = (row_w * 0.16).clamp(84.0, 200.0);
    if let Some(ds_act) = draw_dataset_name_button(
        &mut left_ui,
        session,
        &pal,
        max_ds_btn_w,
        is_temporary,
        !seg_busy && !stroke_active,
    ) {
        action = Some(ds_act);
    }

    let left_end_x = left_ui.min_rect().right().min(right_left_x);

    let zone_left = left_end_x + 6.0;
    let zone_right = right_left_x;
    let zone_w = (zone_right - zone_left).max(0.0);
    const DIV_W: f32 = 10.0;
    if zone_w >= DIV_W {
        let div_rect = Rect::from_min_max(
            Pos2::new(zone_right - DIV_W, row_rect.top()),
            Pos2::new(zone_right, row_rect.bottom()),
        );
        let mut div_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("topbar-channels-div")
                .max_rect(div_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        div_ui.set_clip_rect(div_rect.intersect(ui.clip_rect()));
        div_ui.spacing_mut().item_spacing.x = 0.0;
        draw_bar_divider(&mut div_ui, row_h, pal.border);

        let strip_avail_w = (zone_w - DIV_W).max(0.0);
        if strip_avail_w >= 1.0 {
            let strip_rect = Rect::from_min_size(
                Pos2::new(zone_left, row_rect.top()),
                Vec2::new(strip_avail_w, row_h),
            );
            let mut ch_ui = ui.new_child(
                UiBuilder::new()
                    .id_salt("topbar-channels")
                    .max_rect(strip_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            ch_ui.set_clip_rect(strip_rect.intersect(ui.clip_rect()));
            ch_ui.spacing_mut().item_spacing.x = 0.0;
            if let Some(ch_act) =
                show_channels_bar(&mut ch_ui, session, UiSurface::Desktop, active_tab_id)
            {
                action = Some(ch_act);
            }
        }
    }

    action
}

fn draw_dataset_name_button(
    ui: &mut egui::Ui,
    session: &ViewerSession,
    pal: &UiPalette,
    max_btn_w: f32,
    is_temporary: bool,
    can_save_dataset: bool,
) -> Option<TopBarAction> {
    let m = session.manifest();
    let unit = session.state().effective_physical_unit(m);
    let eff_unit = unit.unwrap_or(PhysicalUnit::Micrometer);
    let ext = dataset_physical_extent(m) / eff_unit.micrometers_per_unit();

    let name_font = FontId::new(12.5, semibold_family());
    let painter = ui.painter();
    let btn_chrome_w = 18.0;
    let suffix = if is_temporary { " (Temp)" } else { "" };
    let suffix_w = if is_temporary {
        measure_text_width(painter, suffix, &name_font)
    } else {
        0.0
    };
    let max_text_w = (max_btn_w - btn_chrome_w - suffix_w).max(16.0);
    let (display_name, _) = truncate_to_width(painter, &m.dataset_name, &name_font, max_text_w);
    let btn_text = format!("{display_name}{suffix}");

    let mut action = None;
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
    action
}
