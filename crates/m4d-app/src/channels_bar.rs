use crate::icons::{Icon, paint_icon, toolbar_icon_button};
use crate::intensity_window::{channel_value_reserve, format_channel_readout};
use crate::theme::{UiPalette, UiSurface, semibold_family};
use crate::viewer_bar::{TopBarAction, measure_text_width, truncate_to_width};
use crate::widgets::paint_channel_swatch;
use egui::{
    Align, Align2, CornerRadius, FontId, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, UiBuilder,
    Vec2,
};
use m4d_render::Colormap;
use m4d_viewer::{ChannelSelection, ViewerCommand, ViewerSession};
use std::time::Duration;

const EYE_WIDTH: f32 = 26.0;
const SWATCH_SIZE: f32 = 14.0;
const MIN_LABEL_W: f32 = 24.0;
const MAX_LABEL_W: f32 = 140.0;
const TAB_GAP: f32 = 5.0;
const SCROLL_BTN_W: f32 = 20.0;
const SCROLL_GAP: f32 = 3.0;
const HOVER_SCROLL_SPEED: f32 = 220.0;
const CLICK_NUDGE_PX: f32 = 120.0;

#[derive(Clone, Copy)]
enum ChannelTabKind {
    Intensity(usize),
    Segmentation(u32),
    Tracks(u32),
}

struct ChannelTabSpec {
    kind: ChannelTabKind,
    id_tag: (u8, u32),
    swatch: Option<([f32; 3], Colormap)>,
    full_label: String,
    display_title: String,
    selected: bool,
    visible: bool,
    value_slot: Option<(String, f32, bool)>,
    label_w: f32,
    total_w: f32,
}

#[derive(Clone, Copy, Default)]
struct ChannelStripScrollState {
    scroll_x: f32,
    last_selection: Option<ChannelSelection>,
}

pub fn show_channels_bar(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    surface: UiSurface,
    tab_id: u64,
) -> Option<TopBarAction> {
    let strip_avail_w = ui.available_width();
    if surface == UiSurface::Desktop && strip_avail_w < 1.0 {
        return None;
    }

    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());
    let tab_h = if surface == UiSurface::Desktop {
        26.0
    } else {
        28.0
    };
    let plus_w = tab_h;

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
        let fixed_chrome_w = 5.0
            + (SWATCH_SIZE + 4.0)
            + value_slot.as_ref().map_or(0.0, |(_, w, _)| 6.0 + *w)
            + 4.0
            + EYE_WIDTH;
        let label_w = measure_text_width(painter, &ch_info.label, &label_font)
            .clamp(MIN_LABEL_W, MAX_LABEL_W);
        let total_w = (fixed_chrome_w + label_w).ceil();
        specs.push(ChannelTabSpec {
            kind: ChannelTabKind::Intensity(idx),
            id_tag: (0, idx as u32),
            swatch: Some((app.color, app.colormap)),
            full_label: ch_info.label.clone(),
            display_title: ch_info.label.clone(),
            selected: is_sel,
            visible: app.visible,
            value_slot,
            label_w,
            total_w,
        });
    }

    let seg_channels = session.annotations().seg_channels();
    for sc in &seg_channels {
        let dirty = session
            .annotations()
            .seg()
            .is_some_and(|s| s.is_channel_dirty(sc.id));
        specs.push(build_annotation_spec(
            painter,
            &label_font,
            ChannelTabKind::Segmentation(sc.id),
            (1, sc.id),
            &sc.name,
            sel == ChannelSelection::Segmentation(sc.id),
            sc.visible,
            dirty,
        ));
    }

    let tr_channels = session.annotations().track_channels();
    for tc in &tr_channels {
        let dirty = session
            .annotations()
            .tracks()
            .is_some_and(|t| t.is_channel_dirty(tc.id));
        specs.push(build_annotation_spec(
            painter,
            &label_font,
            ChannelTabKind::Tracks(tc.id),
            (2, tc.id),
            &tc.name,
            sel == ChannelSelection::Tracks(tc.id),
            tc.visible,
            dirty,
        ));
    }

    let seg_busy = session.annotations().is_seg_job_running();

    if surface == UiSurface::Vr {
        egui::ScrollArea::horizontal()
            .id_salt("channels-strip-vr")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_height(tab_h);
                    ui.spacing_mut().item_spacing.x = TAB_GAP;
                    draw_channel_tabs_and_plus(
                        ui,
                        session,
                        &pal,
                        &specs,
                        &seg_channels,
                        &tr_channels,
                        &label_font,
                        &val_font,
                        tab_h,
                        seg_busy,
                        false,
                        &mut action,
                    );
                });
            });
        return action;
    }

    let total_content_w: f32 =
        specs.iter().map(|s| s.total_w).sum::<f32>() + TAB_GAP * (specs.len() as f32) + plus_w;

    let row_h = ui.available_height().max(tab_h);
    let (_, strip_rect) = ui.allocate_space(Vec2::new(strip_avail_w, row_h));
    let item_top = strip_rect.center().y - tab_h * 0.5;

    let overflows = total_content_w > strip_avail_w + 0.5;
    let show_scroll_btns = overflows && strip_avail_w >= 64.0;
    let left_btn_rect = Rect::from_min_size(
        Pos2::new(strip_rect.left(), item_top),
        Vec2::new(SCROLL_BTN_W, tab_h),
    );
    let right_btn_rect = Rect::from_min_size(
        Pos2::new(strip_rect.right() - SCROLL_BTN_W, item_top),
        Vec2::new(SCROLL_BTN_W, tab_h),
    );
    let viewport_rect = if show_scroll_btns {
        let vl = left_btn_rect.right() + SCROLL_GAP;
        let vr = (right_btn_rect.left() - SCROLL_GAP).max(vl);
        Rect::from_min_max(Pos2::new(vl, item_top), Pos2::new(vr, item_top + tab_h))
    } else {
        Rect::from_min_size(
            Pos2::new(strip_rect.left(), item_top),
            Vec2::new(strip_avail_w, tab_h),
        )
    };

    let state_id = egui::Id::unique(("channels-scroll", tab_id));
    let mut scroll_state: ChannelStripScrollState = ui
        .ctx()
        .data_mut(|d| d.get_temp(state_id))
        .unwrap_or_default();
    let max_scroll = (total_content_w - viewport_rect.width()).max(0.0);

    if scroll_state.last_selection != Some(sel) {
        let mut cursor = 0.0f32;
        for spec in &specs {
            let x0 = cursor;
            let x1 = cursor + spec.total_w;
            if spec.selected {
                let vw = viewport_rect.width();
                if x0 < scroll_state.scroll_x {
                    scroll_state.scroll_x = x0;
                } else if x1 > scroll_state.scroll_x + vw {
                    scroll_state.scroll_x = (x1 - vw).max(0.0);
                }
                break;
            }
            cursor = x1 + TAB_GAP;
        }
        scroll_state.last_selection = Some(sel);
    }
    scroll_state.scroll_x = scroll_state.scroll_x.clamp(0.0, max_scroll);

    if ui.is_enabled()
        && overflows
        && ui.rect_contains_pointer(viewport_rect)
        && ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| ui.ctx().layer_id_at(p) == Some(ui.layer_id()))
    {
        let wheel = ui.input(|i| i.smooth_scroll_delta.x + i.smooth_scroll_delta.y);
        if wheel.abs() > 1e-3 {
            scroll_state.scroll_x = (scroll_state.scroll_x - wheel).clamp(0.0, max_scroll);
            ui.ctx().input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
        }
    }

    if show_scroll_btns {
        let left_sense = if ui.is_enabled() && scroll_state.scroll_x > 0.5 {
            Sense::click()
        } else {
            Sense::hover()
        };
        let right_sense = if ui.is_enabled() && scroll_state.scroll_x < max_scroll - 0.5 {
            Sense::click()
        } else {
            Sense::hover()
        };
        let left_resp = ui.interact(
            left_btn_rect,
            ui.scope_id().with("channels-scroll-left"),
            left_sense,
        );
        let right_resp = ui.interact(
            right_btn_rect,
            ui.scope_id().with("channels-scroll-right"),
            right_sense,
        );

        let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.05);
        if ui.is_enabled() {
            if left_resp.clicked() && scroll_state.scroll_x > 0.5 {
                scroll_state.scroll_x = (scroll_state.scroll_x - CLICK_NUDGE_PX).max(0.0);
            } else if left_resp.hovered() && scroll_state.scroll_x > 0.5 {
                scroll_state.scroll_x = (scroll_state.scroll_x - HOVER_SCROLL_SPEED * dt).max(0.0);
            }
            if right_resp.clicked() && scroll_state.scroll_x < max_scroll - 0.5 {
                scroll_state.scroll_x = (scroll_state.scroll_x + CLICK_NUDGE_PX).min(max_scroll);
            } else if right_resp.hovered() && scroll_state.scroll_x < max_scroll - 0.5 {
                scroll_state.scroll_x =
                    (scroll_state.scroll_x + HOVER_SCROLL_SPEED * dt).min(max_scroll);
            }
        }

        let can_left = scroll_state.scroll_x > 0.5;
        let can_right = scroll_state.scroll_x < max_scroll - 0.5;
        if ui.is_enabled()
            && ((left_resp.hovered() && can_left) || (right_resp.hovered() && can_right))
        {
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }

        paint_scroll_chevron_button(
            ui,
            left_btn_rect,
            &left_resp,
            Icon::ChevronLeft,
            ui.is_enabled() && can_left,
            "Scroll channels left",
            &pal,
        );
        paint_scroll_chevron_button(
            ui,
            right_btn_rect,
            &right_resp,
            Icon::ChevronRight,
            ui.is_enabled() && can_right,
            "Scroll channels right",
            &pal,
        );
    }

    ui.ctx().data_mut(|d| d.insert_temp(state_id, scroll_state));

    let content_rect = Rect::from_min_size(
        Pos2::new(
            viewport_rect.left() - scroll_state.scroll_x,
            viewport_rect.top(),
        ),
        Vec2::new(total_content_w + 4.0, tab_h),
    );
    let mut content_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("channels-viewport")
            .max_rect(content_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    content_ui.set_clip_rect(viewport_rect.intersect(ui.clip_rect()));
    content_ui.spacing_mut().item_spacing.x = TAB_GAP;

    draw_channel_tabs_and_plus(
        &mut content_ui,
        session,
        &pal,
        &specs,
        &seg_channels,
        &tr_channels,
        &label_font,
        &val_font,
        tab_h,
        seg_busy,
        true,
        &mut action,
    );

    action
}

#[allow(clippy::too_many_arguments)]
fn build_annotation_spec(
    painter: &egui::Painter,
    label_font: &FontId,
    kind: ChannelTabKind,
    id_tag: (u8, u32),
    name: &str,
    selected: bool,
    visible: bool,
    dirty: bool,
) -> ChannelTabSpec {
    let display_title = if dirty {
        format!("{name}*")
    } else {
        name.to_string()
    };
    let reserve = format!("{name}*");
    let fixed_chrome_w = 8.0 + 4.0 + EYE_WIDTH;
    let label_w = measure_text_width(painter, &reserve, label_font).clamp(MIN_LABEL_W, MAX_LABEL_W);
    let total_w = (fixed_chrome_w + label_w).ceil();
    ChannelTabSpec {
        kind,
        id_tag,
        swatch: None,
        full_label: name.to_string(),
        display_title,
        selected,
        visible,
        value_slot: None,
        label_w,
        total_w,
    }
}

fn paint_scroll_chevron_button(
    ui: &mut egui::Ui,
    rect: Rect,
    resp: &egui::Response,
    icon: Icon,
    enabled: bool,
    tooltip: &str,
    pal: &UiPalette,
) {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tooltip));
    if ui.is_rect_visible(rect) {
        let bg = if enabled && resp.hovered() {
            pal.control_hover
        } else {
            pal.control
        };
        let border = if enabled && resp.hovered() {
            pal.border_strong
        } else {
            pal.border
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(3),
            bg,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );
        let fg = if !enabled {
            pal.text_muted.gamma_multiply(0.45)
        } else if resp.hovered() {
            pal.text_primary
        } else {
            pal.text_secondary
        };
        let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(11.0));
        paint_icon(ui.painter(), icon_rect, icon, fg);
    }
    resp.clone().on_hover_text(tooltip);
}

#[allow(clippy::too_many_arguments)]
fn draw_channel_tabs_and_plus(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    pal: &UiPalette,
    specs: &[ChannelTabSpec],
    seg_channels: &[m4d_annotations::SegmentationChannel],
    tr_channels: &[m4d_annotations::TrackChannel],
    label_font: &FontId,
    val_font: &FontId,
    tab_h: f32,
    seg_busy: bool,
    guard_offscreen_popup: bool,
    action: &mut Option<TopBarAction>,
) {
    for spec in specs {
        let (body_clicked, eye_clicked) =
            draw_channel_tab(ui, pal, spec, label_font, val_font, tab_h);
        if body_clicked {
            select_channel_tab(session, spec.kind);
            *action = Some(TopBarAction::SelectDynamicTab);
        }
        if eye_clicked {
            let now_visible = !spec.visible;
            toggle_channel_tab_visibility(
                session,
                spec.kind,
                now_visible,
                seg_channels,
                tr_channels,
            );
            if now_visible {
                select_channel_tab(session, spec.kind);
                *action = Some(TopBarAction::SelectDynamicTab);
            }
        }
    }

    let popup_id = ui.make_persistent_id("add-annotation-menu");
    let popup_open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let plus_resp = toolbar_icon_button(
        ui,
        Icon::Plus,
        tab_h,
        popup_open,
        !seg_busy,
        "Add annotation channel",
    );
    if guard_offscreen_popup && !plus_resp.interact_rect.is_positive() {
        egui::Popup::close_id(ui.ctx(), popup_id);
    }
    egui::Popup::menu(&plus_resp).id(popup_id).show(|ui| {
        ui.set_min_width(188.0);
        if ui
            .add_enabled(!seg_busy, egui::Button::new("Add segmentation channel"))
            .on_hover_text("Create an empty segmentation channel")
            .clicked()
        {
            let n = session.annotations().seg_channels().len() + 1;
            if session
                .create_seg_channel(&format!("Segmentation {n}"))
                .is_ok()
            {
                *action = Some(TopBarAction::SelectDynamicTab);
            }
            ui.close();
        }
        if ui
            .add_enabled(!seg_busy, egui::Button::new("Add tracks channel"))
            .on_hover_text("Create an empty tracks channel")
            .clicked()
        {
            let n = session.annotations().track_channels().len() + 1;
            if session.create_track_channel(&format!("Tracks {n}")).is_ok() {
                *action = Some(TopBarAction::SelectDynamicTab);
            }
            ui.close();
        }
        let ro_segs: Vec<_> = seg_channels.iter().filter(|s| s.read_only).collect();
        if !ro_segs.is_empty() {
            ui.separator();
            for sc in ro_segs {
                if ui
                    .add_enabled(!seg_busy, egui::Button::new(format!("Copy {}", sc.name)))
                    .on_hover_text(format!("Create an editable copy of {}", sc.name))
                    .clicked()
                {
                    *action = Some(TopBarAction::OpenCopySegModal(sc.id));
                    ui.close();
                }
            }
        }
    });
}

fn draw_channel_tab(
    ui: &mut egui::Ui,
    pal: &UiPalette,
    spec: &ChannelTabSpec,
    label_font: &FontId,
    val_font: &FontId,
    tab_h: f32,
) -> (bool, bool) {
    let (_, tab_rect) = ui.allocate_space(Vec2::new(spec.total_w, tab_h));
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
        if body_resp.hovered() {
            let body_bg = if spec.selected {
                pal.highlight_hover
            } else {
                pal.control_hover
            };
            painter.rect_filled(
                body_rect.shrink2(Vec2::new(1.0, 1.0)),
                CornerRadius::same(2),
                body_bg,
            );
        }
        if eye_resp.hovered() {
            let eye_bg = if spec.selected {
                pal.highlight_hover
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

        let mut cursor_x = tab_rect.left() + if spec.swatch.is_some() { 5.0 } else { 8.0 };
        let cy = tab_rect.center().y;

        if let Some((rgb, cmap)) = spec.swatch {
            let sw = Rect::from_center_size(
                Pos2::new(cursor_x + SWATCH_SIZE * 0.5, cy),
                Vec2::splat(SWATCH_SIZE),
            );
            paint_channel_swatch(
                painter,
                sw,
                2.0,
                rgb,
                cmap,
                Stroke::new(1.0, pal.border_strong),
            );
            cursor_x += SWATCH_SIZE + 4.0;
        }

        let (shown_label, _) =
            truncate_to_width(painter, &spec.display_title, label_font, spec.label_w);
        let label_rect = Rect::from_min_max(
            Pos2::new(cursor_x, tab_rect.top()),
            Pos2::new(cursor_x + spec.label_w + 1.0, tab_rect.bottom()),
        );
        ui.painter_at(label_rect).text(
            Pos2::new(label_rect.left(), cy),
            Align2::LEFT_CENTER,
            &shown_label,
            label_font.clone(),
            pal.text_primary,
        );
        cursor_x += spec.label_w;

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
