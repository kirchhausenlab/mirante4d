use crate::channel_tab_draw::{
    ChannelTabKind, ChannelTabSpec, EYE_WIDTH, SWATCH_SIZE, draw_channel_tabs_and_plus,
    paint_scroll_chevron_button,
};
use crate::icons::Icon;
use crate::intensity_window::{channel_value_reserve, format_channel_readout};
use crate::theme::{UiPalette, UiSurface, semibold_family};
use crate::tooltips::{InteractiveSense, tip_interact};
use crate::viewer_bar::{TopBarAction, measure_text_width};
use egui::{Align, FontId, Layout, Pos2, Rect, UiBuilder, Vec2};
use m4d_viewer::{ChannelSelection, ViewerSession};
use std::time::Duration;

const MIN_LABEL_W: f32 = 24.0;
const MAX_LABEL_W: f32 = 140.0;
const TAB_GAP: f32 = 5.0;
const SCROLL_BTN_W: f32 = 20.0;
const SCROLL_GAP: f32 = 3.0;
const HOVER_SCROLL_SPEED: f32 = 220.0;
const CLICK_NUDGE_PX: f32 = 120.0;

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
    if strip_avail_w < 1.0 {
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

    let total_content_w: f32 =
        specs.iter().map(|s| s.total_w).sum::<f32>() + TAB_GAP * (specs.len() as f32) + plus_w;

    let row_h = if surface == UiSurface::Desktop {
        ui.available_height().max(tab_h)
    } else {
        tab_h
    };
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
        let dt = ui.input(|i| i.stable_dt).clamp(0.0, 0.05);
        let left_kind = if ui.is_enabled() && scroll_state.scroll_x > 0.5 {
            InteractiveSense::Click
        } else {
            InteractiveSense::Hover
        };
        let left_id = ui.scope_id().with("channels-scroll-left");
        let _ = tip_interact(
            ui,
            left_btn_rect,
            left_id,
            left_kind,
            "Scroll channels left",
            |ui, resp| {
                if ui.is_enabled() {
                    if resp.clicked() && scroll_state.scroll_x > 0.5 {
                        scroll_state.scroll_x = (scroll_state.scroll_x - CLICK_NUDGE_PX).max(0.0);
                    } else if resp.hovered() && scroll_state.scroll_x > 0.5 {
                        scroll_state.scroll_x =
                            (scroll_state.scroll_x - HOVER_SCROLL_SPEED * dt).max(0.0);
                    }
                }
                let can_left = scroll_state.scroll_x > 0.5;
                if ui.is_enabled() && resp.hovered() && can_left {
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                }
                let enabled = ui.is_enabled() && can_left;
                paint_scroll_chevron_button(
                    ui,
                    left_btn_rect,
                    resp,
                    Icon::ChevronLeft,
                    enabled,
                    &pal,
                );
                (
                    (),
                    egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Scroll channels left"),
                )
            },
        );

        let right_kind = if ui.is_enabled() && scroll_state.scroll_x < max_scroll - 0.5 {
            InteractiveSense::Click
        } else {
            InteractiveSense::Hover
        };
        let right_id = ui.scope_id().with("channels-scroll-right");
        let _ = tip_interact(
            ui,
            right_btn_rect,
            right_id,
            right_kind,
            "Scroll channels right",
            |ui, resp| {
                if ui.is_enabled() {
                    if resp.clicked() && scroll_state.scroll_x < max_scroll - 0.5 {
                        scroll_state.scroll_x =
                            (scroll_state.scroll_x + CLICK_NUDGE_PX).min(max_scroll);
                    } else if resp.hovered() && scroll_state.scroll_x < max_scroll - 0.5 {
                        scroll_state.scroll_x =
                            (scroll_state.scroll_x + HOVER_SCROLL_SPEED * dt).min(max_scroll);
                    }
                }
                let can_right = scroll_state.scroll_x < max_scroll - 0.5;
                if ui.is_enabled() && resp.hovered() && can_right {
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                }
                let enabled = ui.is_enabled() && can_right;
                paint_scroll_chevron_button(
                    ui,
                    right_btn_rect,
                    resp,
                    Icon::ChevronRight,
                    enabled,
                    &pal,
                );
                (
                    (),
                    egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Scroll channels right"),
                )
            },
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
