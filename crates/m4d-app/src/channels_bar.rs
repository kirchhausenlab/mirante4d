use crate::icons::{Icon, paint_icon, toolbar_icon_button};
use crate::intensity_window::{channel_value_reserve, format_channel_readout};
use crate::theme::{UiPalette, UiSurface, semibold_family};
use crate::viewer_bar::{TopBarAction, measure_text_width, truncate_to_width};
use crate::widgets::srgb_to_color32;
use egui::{
    Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2,
};
use m4d_viewer::{ChannelSelection, LayoutMode, PanelKind, ViewerCommand, ViewerSession};

const TAB_HEIGHT: f32 = 28.0;
const EYE_WIDTH: f32 = 26.0;
const SWATCH_SIZE: f32 = 10.0;
const MIN_LABEL_W: f32 = 24.0;
const MAX_LABEL_W: f32 = 140.0;

#[derive(Clone, Copy)]
enum ChannelTabKind {
    Intensity(usize),
    Segmentation(u32),
    Tracks(u32),
}

struct ChannelTabSpec {
    kind: ChannelTabKind,
    id_tag: (u8, u32),
    swatch: Option<Color32>,
    full_label: String,
    display_title: String,
    selected: bool,
    visible: bool,
    value_slot: Option<(String, f32, bool)>,
    fixed_chrome_w: f32,
    natural_label_w: f32,
    assigned_label_w: f32,
}

pub fn show_channels_bar(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    surface: UiSurface,
) -> Option<TopBarAction> {
    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());

    let avail_w = ui.available_width().max(120.0);
    let right_controls_w = if surface == UiSurface::Desktop {
        142.0
    } else {
        0.0
    };
    let strip_w = (avail_w - right_controls_w).max(120.0);

    let label_font = FontId::new(12.0, semibold_family());
    let val_font = FontId::monospace(11.5);
    let painter = ui.painter();
    let em_dash_w = measure_text_width(painter, "—", &val_font);

    let sel = session.state().selection;
    let hover_vals = session
        .state()
        .hover
        .as_ref()
        .filter(|h| h.hit)
        .map(|h| h.channel_values.clone());

    let mut specs: Vec<ChannelTabSpec> = Vec::new();
    let ch_count = session.state().channels.len();
    for idx in 0..ch_count {
        let app = session.state().channels[idx];
        let ch_info = &session.manifest().channels[idx];
        let is_sel = sel == ChannelSelection::Intensity(idx);
        let value_slot = if surface == UiSurface::Desktop {
            let reserve = channel_value_reserve(ch_info);
            let slot_w = measure_text_width(painter, &reserve, &val_font).max(em_dash_w);
            let live = if app.visible {
                hover_vals
                    .as_ref()
                    .and_then(|v| v.get(idx).copied())
                    .filter(|v| v.is_finite())
                    .map(|v| {
                        let src = ch_info.package_to_source(f64::from(v));
                        format_channel_readout(ch_info, src)
                    })
            } else {
                None
            };
            let is_live = live.is_some();
            let txt = live.unwrap_or_else(|| "—".to_string());
            Some((txt, slot_w, is_live))
        } else {
            None
        };
        let fixed_chrome_w = 7.0
            + (SWATCH_SIZE + 6.0)
            + value_slot.as_ref().map_or(0.0, |(_, w, _)| 6.0 + *w)
            + 4.0
            + EYE_WIDTH;
        let natural_label_w = measure_text_width(painter, &ch_info.label, &label_font)
            .clamp(MIN_LABEL_W, MAX_LABEL_W);
        specs.push(ChannelTabSpec {
            kind: ChannelTabKind::Intensity(idx),
            id_tag: (0, idx as u32),
            swatch: Some(srgb_to_color32(app.color)),
            full_label: ch_info.label.clone(),
            display_title: ch_info.label.clone(),
            selected: is_sel,
            visible: app.visible,
            value_slot,
            fixed_chrome_w,
            natural_label_w,
            assigned_label_w: natural_label_w,
        });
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
        let fixed_chrome_w = 8.0 + 4.0 + EYE_WIDTH;
        let natural_label_w =
            measure_text_width(painter, &title, &label_font).clamp(MIN_LABEL_W, MAX_LABEL_W);
        specs.push(ChannelTabSpec {
            kind: ChannelTabKind::Segmentation(sc.id),
            id_tag: (1, sc.id),
            swatch: None,
            full_label: sc.name.clone(),
            display_title: title,
            selected: is_sel,
            visible: sc.visible,
            value_slot: None,
            fixed_chrome_w,
            natural_label_w,
            assigned_label_w: natural_label_w,
        });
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
        let fixed_chrome_w = 8.0 + 4.0 + EYE_WIDTH;
        let natural_label_w =
            measure_text_width(painter, &title, &label_font).clamp(MIN_LABEL_W, MAX_LABEL_W);
        specs.push(ChannelTabSpec {
            kind: ChannelTabKind::Tracks(tc.id),
            id_tag: (2, tc.id),
            swatch: None,
            full_label: tc.name.clone(),
            display_title: title,
            selected: is_sel,
            visible: tc.visible,
            value_slot: None,
            fixed_chrome_w,
            natural_label_w,
            assigned_label_w: natural_label_w,
        });
    }

    assign_label_widths(&mut specs, strip_w, 5.0, TAB_HEIGHT);

    let seg_busy = session.annotations().is_seg_job_running();

    ui.horizontal(|ui| {
        ui.set_height(30.0);
        ui.spacing_mut().item_spacing.x = 5.0;

        ui.allocate_ui_with_layout(
            Vec2::new(strip_w, 30.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("channels-strip")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.set_height(TAB_HEIGHT);
                            ui.spacing_mut().item_spacing.x = 5.0;

                            for spec in &specs {
                                let (body_clicked, eye_clicked) =
                                    draw_channel_tab(ui, &pal, spec, &label_font, &val_font);
                                if body_clicked {
                                    select_channel_tab(session, spec.kind);
                                    action = Some(TopBarAction::SelectDynamicTab);
                                }
                                if eye_clicked {
                                    let now_visible = !spec.visible;
                                    toggle_channel_tab_visibility(
                                        session,
                                        spec.kind,
                                        now_visible,
                                        &seg_channels,
                                        &tr_channels,
                                    );
                                    if now_visible {
                                        select_channel_tab(session, spec.kind);
                                        action = Some(TopBarAction::SelectDynamicTab);
                                    }
                                }
                            }

                            let popup_id = ui.make_persistent_id("add-annotation-menu");
                            let popup_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
                            let plus_resp = toolbar_icon_button(
                                ui,
                                Icon::Plus,
                                TAB_HEIGHT,
                                popup_open,
                                !seg_busy,
                                "Add annotation channel",
                            );
                            egui::Popup::menu(&plus_resp).id(popup_id).show(|ui| {
                                ui.set_min_width(188.0);
                                if ui
                                    .add_enabled(
                                        !seg_busy,
                                        egui::Button::new("Add segmentation channel"),
                                    )
                                    .on_hover_text("Create an empty segmentation channel")
                                    .clicked()
                                {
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
                                if ui
                                    .add_enabled(!seg_busy, egui::Button::new("Add tracks channel"))
                                    .on_hover_text("Create an empty tracks channel")
                                    .clicked()
                                {
                                    let n = session.annotations().track_channels().len() + 1;
                                    if let Ok(ch) = session
                                        .annotations_mut()
                                        .create_track_channel(&format!("Tracks {n}"))
                                    {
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
                                        if ui
                                            .add_enabled(
                                                !seg_busy,
                                                egui::Button::new(format!("Copy {}", sc.name)),
                                            )
                                            .on_hover_text(format!(
                                                "Create an editable copy of {}",
                                                sc.name
                                            ))
                                            .clicked()
                                        {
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
                ui.spacing_mut().item_spacing.x = 4.0;
                let layout = session.state().layout;
                for (mode, kind, lbl) in [
                    (LayoutMode::Yz, PanelKind::Yz, "YZ"),
                    (LayoutMode::Xz, PanelKind::Xz, "XZ"),
                    (LayoutMode::Xy, PanelKind::Xy, "XY"),
                    (LayoutMode::Volume3D, PanelKind::Volume3D, "3D"),
                ] {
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
                    .min_size(Vec2::new(30.0, TAB_HEIGHT));
                    if ui.add(btn).on_hover_text(tip).clicked() {
                        if active {
                            session.dispatch(ViewerCommand::ToggleMaximizePanel(kind));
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

fn assign_label_widths(specs: &mut [ChannelTabSpec], strip_w: f32, gap: f32, plus_w: f32) {
    if specs.is_empty() {
        return;
    }
    let fixed_total: f32 =
        specs.iter().map(|s| s.fixed_chrome_w).sum::<f32>() + gap * (specs.len() as f32) + plus_w;
    let natural_total: f32 = specs.iter().map(|s| s.natural_label_w).sum();
    let budget = (strip_w - fixed_total).max(0.0);
    if natural_total <= budget {
        for s in specs {
            s.assigned_label_w = s.natural_label_w;
        }
        return;
    }
    let min_total = MIN_LABEL_W * (specs.len() as f32);
    if budget <= min_total {
        for s in specs {
            s.assigned_label_w = MIN_LABEL_W;
        }
        return;
    }
    let mut lo = MIN_LABEL_W;
    let mut hi = MAX_LABEL_W;
    for _ in 0..16 {
        let mid = (lo + hi) * 0.5;
        let used: f32 = specs.iter().map(|s| s.natural_label_w.min(mid)).sum();
        if used <= budget {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    for s in specs {
        s.assigned_label_w = s.natural_label_w.min(lo).max(MIN_LABEL_W);
    }
}

fn draw_channel_tab(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    spec: &ChannelTabSpec,
    label_font: &FontId,
    val_font: &FontId,
) -> (bool, bool) {
    let total_w = spec.fixed_chrome_w + spec.assigned_label_w;
    let (_, tab_rect) = ui.allocate_space(Vec2::new(total_w, TAB_HEIGHT));
    let id = ui.scope_id().with(("channel-tab", spec.id_tag));

    let eye_rect = Rect::from_min_max(
        Pos2::new(tab_rect.right() - EYE_WIDTH, tab_rect.top()),
        tab_rect.max,
    );
    let body_rect = Rect::from_min_max(tab_rect.min, Pos2::new(eye_rect.left(), tab_rect.bottom()));

    let body_resp = ui.interact(body_rect, id.with("body"), Sense::click());
    body_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Tab, true, &spec.full_label));

    let eye_tip = if spec.visible {
        format!("Hide {}", spec.full_label)
    } else {
        format!("Show {}", spec.full_label)
    };
    let eye_resp = ui.interact(eye_rect, id.with("eye"), Sense::click());
    eye_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &eye_tip));

    if ui.is_rect_visible(tab_rect) {
        let painter = ui.painter();
        let base_bg = if spec.selected {
            pal.highlight
        } else {
            pal.control
        };
        let border_col = if spec.selected {
            pal.indicator
        } else if body_resp.hovered() || eye_resp.hovered() {
            pal.border_strong
        } else {
            pal.border
        };

        painter.rect_filled(tab_rect, CornerRadius::same(3), base_bg);
        if !spec.selected && body_resp.hovered() {
            painter.rect_filled(
                body_rect.shrink2(Vec2::new(1.0, 1.0)),
                CornerRadius::same(2),
                pal.control_hover,
            );
        }
        if eye_resp.hovered() {
            let eye_bg = if spec.selected {
                pal.control_hover.gamma_multiply(1.12)
            } else {
                pal.control_hover
            };
            painter.rect_filled(
                eye_rect.shrink2(Vec2::new(1.0, 1.0)),
                CornerRadius::same(2),
                eye_bg,
            );
        }
        painter.rect_stroke(
            tab_rect,
            CornerRadius::same(3),
            Stroke::new(1.0, border_col),
            StrokeKind::Inside,
        );

        if spec.selected {
            let bar = Rect::from_min_max(
                Pos2::new(tab_rect.left() + 1.0, tab_rect.bottom() - 2.0),
                Pos2::new(tab_rect.right() - 1.0, tab_rect.bottom()),
            );
            painter.rect_filled(bar, 0.0, pal.indicator);
        }

        let mut cursor_x = tab_rect.left() + if spec.swatch.is_some() { 7.0 } else { 8.0 };
        let cy = tab_rect.center().y;

        if let Some(col) = spec.swatch {
            let sw = Rect::from_center_size(
                Pos2::new(cursor_x + SWATCH_SIZE * 0.5, cy),
                Vec2::splat(SWATCH_SIZE),
            );
            painter.rect_filled(sw, 2.0, col);
            painter.rect_stroke(
                sw,
                2.0,
                Stroke::new(1.0, pal.border_strong),
                StrokeKind::Inside,
            );
            cursor_x += SWATCH_SIZE + 6.0;
        }

        let (shown_label, _) = truncate_to_width(
            painter,
            &spec.display_title,
            label_font,
            spec.assigned_label_w,
        );
        let label_rect = Rect::from_min_max(
            Pos2::new(cursor_x, tab_rect.top()),
            Pos2::new(cursor_x + spec.assigned_label_w + 1.0, tab_rect.bottom()),
        );
        ui.painter_at(label_rect).text(
            Pos2::new(label_rect.left(), cy),
            Align2::LEFT_CENTER,
            &shown_label,
            label_font.clone(),
            pal.text_primary,
        );
        cursor_x += spec.assigned_label_w;

        if let Some((ref val_txt, val_w, is_live)) = spec.value_slot {
            cursor_x += 6.0;
            let val_rect = Rect::from_min_max(
                Pos2::new(cursor_x, tab_rect.top()),
                Pos2::new(cursor_x + val_w + 1.0, tab_rect.bottom()),
            );
            let val_col = if is_live {
                pal.text_secondary
            } else {
                pal.text_muted
            };
            ui.painter_at(val_rect).text(
                Pos2::new(val_rect.left(), cy),
                Align2::LEFT_CENTER,
                val_txt,
                val_font.clone(),
                val_col,
            );
        }

        let eye_icon = if spec.visible {
            Icon::Eye
        } else {
            Icon::EyeOff
        };
        let eye_fg = if spec.visible || eye_resp.hovered() {
            pal.text_primary
        } else {
            pal.text_muted
        };
        let icon_rect = Rect::from_center_size(eye_rect.center(), Vec2::splat(14.0));
        paint_icon(painter, icon_rect, eye_icon, eye_fg);
    }

    let body_tip = match &spec.value_slot {
        Some((val, _, true)) => format!("Select {} · {}", spec.full_label, val),
        _ => format!("Select {}", spec.full_label),
    };
    let body_clicked = body_resp.on_hover_text(body_tip).clicked();
    let eye_clicked = eye_resp.on_hover_text(eye_tip).clicked();
    (body_clicked, eye_clicked)
}

fn select_channel_tab(session: &mut ViewerSession, kind: ChannelTabKind) {
    match kind {
        ChannelTabKind::Intensity(idx) => {
            session.dispatch(ViewerCommand::SelectChannel(idx));
        }
        ChannelTabKind::Segmentation(id) => {
            session.annotations_mut().select_seg_channel(id);
            session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
                id,
            )));
        }
        ChannelTabKind::Tracks(id) => {
            session.annotations_mut().select_track_channel(id);
            session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Tracks(id)));
        }
    }
}

fn toggle_channel_tab_visibility(
    session: &mut ViewerSession,
    kind: ChannelTabKind,
    visible: bool,
    seg_channels: &[m4d_annotations::SegmentationChannel],
    tr_channels: &[m4d_annotations::TrackChannel],
) {
    match kind {
        ChannelTabKind::Intensity(idx) => {
            session.dispatch(ViewerCommand::SetChannelVisible { ch: idx, visible });
        }
        ChannelTabKind::Segmentation(id) => {
            if let Some(sc) = seg_channels.iter().find(|c| c.id == id) {
                let _ = session
                    .annotations_mut()
                    .set_seg_channel_style(id, visible, sc.opacity);
                session.mark_all_dirty();
            }
        }
        ChannelTabKind::Tracks(id) => {
            if let Some(tc) = tr_channels.iter().find(|c| c.id == id) {
                let mut updated = tc.clone();
                updated.visible = visible;
                if let Some(tracks) = session.annotations_mut().tracks_mut() {
                    let _ = tracks.update_channel_style(&updated);
                }
                session.mark_all_dirty();
            }
        }
    }
}
