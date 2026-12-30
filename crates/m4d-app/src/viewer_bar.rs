use crate::icons::{Icon, icon_button_labeled};
use crate::import_glass::format_glass_reference;
use crate::intensity_window::format_compact_number;
use crate::lod_readouts::{build_lod_summary, draw_stable_lod_readouts};
use crate::readouts_bar::{build_mouse_readouts, draw_mouse_readouts, readout_fonts};
use crate::roi_icons::roi_tool_button;
use crate::start_ui::format_spacing;
use crate::theme::{UiPalette, semibold_family, semibold_text};
use crate::tooltips::{tip_button_enabled, tip_button_min_size, tip_menu_button};
use crate::transient_readouts::{build_transient_readouts, draw_transient_readouts_aligned};
use crate::viewer_menus::draw_left_menus;
use crate::widgets::toggle_button;
use egui::{Align, FontId, Layout, Pos2, Rect, RichText, UiBuilder, Vec2};
use m4d_format::{PhysicalUnit, dataset_physical_extent};
use m4d_viewer::{
    ActiveTool, FrameReport, ReferenceMode, RoiToolKind, ViewerCommand, ViewerSession,
};

pub(crate) const TOP_ROW_HEIGHT: f32 = 34.0;
const R_GAP: f32 = 6.0;
const BTN_GAP: f32 = 3.0;
const ROW1_BTN_PAD_X: f32 = 5.0;
const TOOL_SIZE: f32 = 22.0;
const TOOL_GAP: f32 = 2.0;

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

#[allow(clippy::too_many_arguments)]
fn draw_row1_left(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    btn_h: f32,
    ref_btn_w: f32,
    is_temporary: bool,
    active_drag_or_stroke: bool,
    action: &mut Option<TopBarAction>,
) {
    let prev_btn_pad_x = ui.spacing().button_padding.x;
    ui.spacing_mut().button_padding.x = ROW1_BTN_PAD_X;
    ui.spacing_mut().item_spacing.x = BTN_GAP;
    ui.spacing_mut().interact_size.y = btn_h;
    draw_left_menus(ui, session, is_temporary, active_drag_or_stroke, action);

    let has_glass = session.state().glass_reference.is_some();
    let mode = session.state().reference_mode;
    let is_glass = mode == ReferenceMode::Glass;
    let ref_lbl = if is_glass { "Glass" } else { "Stage" };
    let ref_tip = if !has_glass {
        "No glass reference configured — set one in Settings"
    } else if is_glass {
        "Reference: Glass (click to switch to Stage)"
    } else {
        "Reference: Stage (click to switch to Glass)"
    };
    let clicked_ref = ui
        .add_enabled_ui(has_glass, |ui| {
            toggle_button(
                ui,
                RichText::new(ref_lbl),
                is_glass,
                Vec2::new(ref_btn_w, btn_h),
                ref_tip,
            )
            .clicked()
        })
        .inner;
    if clicked_ref {
        let next = if is_glass {
            ReferenceMode::Stage
        } else {
            ReferenceMode::Glass
        };
        session.dispatch(ViewerCommand::SetReferenceMode(next));
    }

    if tip_button_min_size(
        ui,
        "Reset View",
        Vec2::new(0.0, btn_h),
        "Restore starting camera and slice views",
    )
    .clicked()
    {
        session.dispatch(ViewerCommand::ResetViewAll);
    }
    if tip_button_min_size(
        ui,
        "Enter VR",
        Vec2::new(0.0, btn_h),
        "Connect a VR/AR headset",
    )
    .clicked()
    {
        *action = Some(TopBarAction::EnterVr);
    }

    ui.spacing_mut().item_spacing.x = 0.0;
    ui.add_space(R_GAP - BTN_GAP);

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
            ui.add_space(TOOL_GAP);
        }
        let selected = active_tool == ActiveTool::Roi(kind);
        if roi_tool_button(ui, kind, selected, TOOL_SIZE, tip).clicked() {
            let next = if selected {
                ActiveTool::Hand
            } else {
                ActiveTool::Roi(kind)
            };
            session.dispatch(ViewerCommand::SetActiveTool(next));
        }
    }

    let can_undo = session.annotations().can_undo_any() && !active_drag_or_stroke;
    let can_redo = session.annotations().can_redo_any() && !active_drag_or_stroke;
    ui.add_space(TOOL_GAP);
    if icon_button_labeled(
        ui,
        Icon::Undo,
        TOOL_SIZE,
        false,
        can_undo,
        "Undo",
        "Undo last edit (Ctrl+Z)",
    )
    .clicked()
    {
        *action = Some(TopBarAction::Undo);
    }
    ui.add_space(TOOL_GAP);
    if icon_button_labeled(
        ui,
        Icon::Redo,
        TOOL_SIZE,
        false,
        can_redo,
        "Redo",
        "Redo last edit (Ctrl+Shift+Z)",
    )
    .clicked()
    {
        *action = Some(TopBarAction::Redo);
    }
    ui.spacing_mut().button_padding.x = prev_btn_pad_x;
}

#[allow(clippy::too_many_arguments)]
fn draw_row1_status_linear(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    transient: &crate::transient_readouts::TransientReadouts,
    mouse: &crate::readouts_bar::MouseReadout,
    lods: &crate::lod_readouts::LodSummary<'_>,
    report: &FrameReport,
    pal: &UiPalette,
    fonts: &crate::readouts_bar::ReadoutFonts,
    row_h: f32,
    include_lod: bool,
) {
    if transient.has_any || mouse.hovered_label.is_some() {
        draw_transient_readouts_aligned(
            ui,
            session,
            transient,
            mouse.hovered_label.as_deref(),
            pal,
            fonts,
            row_h,
            None,
        );
        ui.add_space(R_GAP);
    }
    draw_mouse_readouts(ui, pal, fonts, row_h, mouse);
    if include_lod {
        ui.add_space(R_GAP);
        draw_stable_lod_readouts(ui, lods, report, pal, fonts, row_h);
    }
}

pub fn show_top_menu_row1(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    report: &FrameReport,
    is_cpu_fallback: bool,
    is_temporary: bool,
    active_drag_or_stroke: bool,
) -> Option<TopBarAction> {
    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());
    let fonts = readout_fonts();
    let row_w = ui.available_width().max(120.0);
    let row_h = TOP_ROW_HEIGHT;
    let btn_h = 26.0;
    let (_, row_rect) = ui.allocate_space(Vec2::new(row_w, row_h));

    let any_visible = session.state().channels.iter().any(|c| c.visible);
    let lods = build_lod_summary(ui.painter(), session, report, any_visible, &fonts, &pal);
    let mouse = build_mouse_readouts(ui.painter(), session, &fonts);
    let transient =
        build_transient_readouts(ui.painter(), session, report, is_cpu_fallback, &fonts);

    let act_font = ui
        .style()
        .text_styles
        .get(&egui::TextStyle::Body)
        .cloned()
        .unwrap_or_else(|| FontId::proportional(13.0));
    let btn_pad_x = ROW1_BTN_PAD_X * 2.0 + 2.0;
    let ref_btn_w = measure_text_width(ui.painter(), "Stage", &act_font)
        .max(measure_text_width(ui.painter(), "Glass", &act_font))
        .ceil()
        + btn_pad_x;
    let left_est_w = ["File", "Edit", "Analyze", "Help", "Reset View", "Enter VR"]
        .iter()
        .map(|lbl| (measure_text_width(ui.painter(), lbl, &act_font) + btn_pad_x).ceil())
        .sum::<f32>()
        + ref_btn_w
        + BTN_GAP * 6.0
        + R_GAP
        + TOOL_SIZE * 5.0
        + TOOL_GAP * 4.0;
    let lod_w = lods.lod_reserved_w.ceil();
    let label_need_w = mouse
        .hovered_label
        .as_deref()
        .map(|lbl| measure_text_width(ui.painter(), lbl, &fonts.val).ceil() + 1.0)
        .unwrap_or(0.0);
    let mut min_msg_w = transient.required_interactive_w;
    if label_need_w > 0.0 {
        if min_msg_w > 0.0 {
            min_msg_w += 8.0;
        }
        min_msg_w += label_need_w;
    }
    let req_msg_w = if min_msg_w > 0.0 {
        min_msg_w + R_GAP
    } else {
        0.0
    };
    let left_clip = row_rect.intersect(ui.clip_rect());

    if row_w < left_est_w + R_GAP + transient.required_interactive_w.max(80.0) {
        let mut row_host = ui.new_child(
            UiBuilder::new()
                .id_salt("topbar-row1-status-host")
                .max_rect(row_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        row_host.set_clip_rect(left_clip);
        configure_row_scroll_style(&mut row_host);
        egui::ScrollArea::horizontal()
            .id_salt("topbar-row1-status")
            .min_scrolled_width(0.0)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show(&mut row_host, |ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(0.0, row_h),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_height(row_h);
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        draw_row1_left(
                            ui,
                            session,
                            btn_h,
                            ref_btn_w,
                            is_temporary,
                            active_drag_or_stroke,
                            &mut action,
                        );
                        ui.add_space(R_GAP);
                        draw_row1_status_linear(
                            ui, session, &transient, &mouse, &lods, report, &pal, &fonts, row_h,
                            true,
                        );
                    },
                );
            });
        return action;
    }

    let mut left_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("topbar-row1-left")
            .max_rect(row_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    left_ui.set_clip_rect(left_clip);
    draw_row1_left(
        &mut left_ui,
        session,
        btn_h,
        ref_btn_w,
        is_temporary,
        active_drag_or_stroke,
        &mut action,
    );

    let status_left = (left_ui.min_rect().right() + R_GAP).min(row_rect.right());
    let avail_status_w = (row_rect.right() - status_left).max(0.0);
    let pin_lod = avail_status_w >= lod_w + R_GAP + transient.required_interactive_w.max(120.0);
    let status_right = if pin_lod {
        let lod_left = (row_rect.right() - lod_w).max(status_left);
        let lod_rect = Rect::from_min_max(Pos2::new(lod_left, row_rect.top()), row_rect.max);
        let mut lod_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("topbar-row1-lod")
                .max_rect(lod_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        lod_ui.set_clip_rect(lod_rect.intersect(ui.clip_rect()));
        lod_ui.spacing_mut().item_spacing.x = 0.0;
        draw_stable_lod_readouts(&mut lod_ui, &lods, report, &pal, &fonts, row_h);
        (lod_left - R_GAP).max(status_left)
    } else {
        row_rect.right()
    };

    let status_rect = Rect::from_min_max(
        Pos2::new(status_left, row_rect.top()),
        Pos2::new(status_right, row_rect.bottom()),
    );
    if status_rect.width() >= 1.0 {
        let mut status_ui = ui.new_child(
            UiBuilder::new()
                .id_salt("topbar-row1-status-host")
                .max_rect(status_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        status_ui.set_clip_rect(status_rect.intersect(ui.clip_rect()));
        configure_row_scroll_style(&mut status_ui);

        let normal_mode = pin_lod && status_rect.width() >= mouse.total_w + req_msg_w;
        let mut scroll = egui::ScrollArea::horizontal()
            .id_salt("topbar-row1-status")
            .min_scrolled_width(0.0)
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded);
        if normal_mode {
            scroll = scroll.horizontal_scroll_offset(0.0);
        }
        scroll.show(&mut status_ui, |ui| {
            if normal_mode {
                let (_, srect) = ui.allocate_space(Vec2::new(status_rect.width(), row_h));
                let mouse_left = (srect.right() - mouse.total_w).max(srect.left());
                let mouse_rect = Rect::from_min_max(Pos2::new(mouse_left, srect.top()), srect.max);
                let mut mouse_ui = ui.new_child(
                    UiBuilder::new()
                        .id_salt("topbar-row1-fixed-status")
                        .max_rect(mouse_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                mouse_ui.set_clip_rect(mouse_rect.intersect(ui.clip_rect()));
                mouse_ui.spacing_mut().item_spacing.x = 0.0;
                draw_mouse_readouts(&mut mouse_ui, &pal, &fonts, row_h, &mouse);

                let msg_right = (mouse_left - R_GAP).max(srect.left());
                let msg_rect = Rect::from_min_max(srect.min, Pos2::new(msg_right, srect.bottom()));
                if msg_rect.width() >= 1.0 {
                    let mut msg_ui = ui.new_child(
                        UiBuilder::new()
                            .id_salt("topbar-row1-messages")
                            .max_rect(msg_rect)
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    msg_ui.set_clip_rect(msg_rect.intersect(ui.clip_rect()));
                    msg_ui.spacing_mut().item_spacing.x = 0.0;
                    draw_transient_readouts_aligned(
                        &mut msg_ui,
                        session,
                        &transient,
                        mouse.hovered_label.as_deref(),
                        &pal,
                        &fonts,
                        row_h,
                        Some(msg_rect.width()),
                    );
                }
            } else {
                ui.allocate_ui_with_layout(
                    Vec2::new(0.0, row_h),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_height(row_h);
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                        draw_row1_status_linear(
                            ui, session, &transient, &mouse, &lods, report, &pal, &fonts, row_h,
                            !pin_lod,
                        );
                    },
                );
            }
        });
    }

    action
}

pub(crate) fn configure_row_scroll_style(ui: &mut egui::Ui) {
    let scroll = &mut ui.spacing_mut().scroll;
    scroll.floating = true;
    scroll.bar_width = 4.0;
    scroll.floating_width = 2.0;
    scroll.bar_outer_margin = 0.0;
    scroll.floating_allocated_width = 0.0;
}

pub(crate) fn estimate_dataset_name_button_w(
    ui: &egui::Ui,
    session: &ViewerSession,
    max_btn_w: f32,
    is_temporary: bool,
) -> f32 {
    let m = session.manifest();
    let name_font = FontId::new(12.5, semibold_family());
    let painter = ui.painter();
    let btn_chrome_w = (ui.spacing().button_padding.x * 2.0 + 4.0).max(18.0);
    let suffix = if is_temporary { " (Temp)" } else { "" };
    let suffix_w = if is_temporary {
        measure_text_width(painter, suffix, &name_font)
    } else {
        0.0
    };
    let max_text_w = (max_btn_w - btn_chrome_w - suffix_w).max(16.0);
    let (display_name, _) = truncate_to_width(painter, &m.dataset_name, &name_font, max_text_w);
    let btn_text = format!("{display_name}{suffix}");
    (measure_text_width(painter, &btn_text, &name_font) + btn_chrome_w).ceil()
}

pub(crate) fn draw_dataset_name_button(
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
    let btn_chrome_w = (ui.spacing().button_padding.x * 2.0 + 4.0).max(18.0);
    let suffix = if is_temporary { " (Temp)" } else { "" };
    let suffix_w = if is_temporary {
        measure_text_width(painter, suffix, &name_font)
    } else {
        0.0
    };
    let max_text_w = (max_btn_w - btn_chrome_w - suffix_w).max(16.0);
    let (display_name, _) = truncate_to_width(painter, &m.dataset_name, &name_font, max_text_w);
    let btn_text = format!("{display_name}{suffix}");
    let btn_tip = format!("Dataset details: {}", m.dataset_name);

    let mut action = None;
    tip_menu_button(
        ui,
        semibold_text(&btn_text, 12.5).color(pal.text_primary),
        &btn_tip,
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

                    if let Some(gr) = session.state().glass_reference {
                        ui.label(RichText::new("Glass reference").color(pal.text_secondary));
                        ui.label(format_glass_reference(gr));
                        ui.end_row();
                    }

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
                if tip_button_enabled(
                    ui,
                    can_save_dataset,
                    "Save dataset...",
                    "Save this temporary dataset permanently to disk",
                )
                .clicked()
                {
                    action = Some(TopBarAction::SaveTempDataset);
                    ui.close();
                }
            }
        },
    );
    action
}
