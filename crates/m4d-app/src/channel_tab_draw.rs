use crate::icons::{Icon, paint_icon, toolbar_icon_button};
use crate::theme::UiPalette;
use crate::tooltips::{InteractiveSense, tip_button_enabled, tip_interact};
use crate::viewer_bar::{TopBarAction, truncate_to_width};
use crate::widgets::paint_channel_swatch;
use egui::{Align2, CornerRadius, FontId, Pos2, Rect, Stroke, StrokeKind, Vec2};
use m4d_render::Colormap;
use m4d_viewer::{ChannelSelection, ViewerCommand, ViewerSession};

pub(crate) const EYE_WIDTH: f32 = 26.0;
pub(crate) const SWATCH_SIZE: f32 = 14.0;

#[derive(Clone, Copy)]
pub(crate) enum ChannelTabKind {
    Intensity(usize),
    Segmentation(u32),
    Tracks(u32),
}

pub(crate) struct ChannelTabSpec {
    pub(crate) kind: ChannelTabKind,
    pub(crate) id_tag: (u8, u32),
    pub(crate) swatch: Option<([f32; 3], Colormap)>,
    pub(crate) full_label: String,
    pub(crate) display_title: String,
    pub(crate) selected: bool,
    pub(crate) visible: bool,
    pub(crate) value_slot: Option<(String, f32, bool)>,
    pub(crate) label_w: f32,
    pub(crate) total_w: f32,
}

pub(crate) fn paint_scroll_chevron_button(
    ui: &mut egui::Ui,
    rect: Rect,
    resp: &egui::Response,
    icon: Icon,
    enabled: bool,
    pal: &UiPalette,
) {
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
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_channel_tabs_and_plus(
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
        if tip_button_enabled(
            ui,
            !seg_busy,
            "Add segmentation channel",
            "Create an empty segmentation channel",
        )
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
        if tip_button_enabled(
            ui,
            !seg_busy,
            "Add tracks channel",
            "Create an empty tracks channel",
        )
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
                let tip = format!("Create an editable copy of {}", sc.name);
                if tip_button_enabled(ui, !seg_busy, format!("Copy {}", sc.name), &tip).clicked() {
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

    let body_tip = match &spec.value_slot {
        Some((val, _, true)) => format!("Select {} · {}", spec.full_label, val),
        _ => format!("Select {}", spec.full_label),
    };
    let eye_tip = if spec.visible {
        format!("Hide {}", spec.full_label)
    } else {
        format!("Show {}", spec.full_label)
    };

    let (body_hovered, body_resp) = tip_interact(
        ui,
        body_rect,
        id.with("body"),
        InteractiveSense::Click,
        &body_tip,
        |ui, resp| {
            (
                resp.hovered(),
                egui::WidgetInfo::labeled(egui::Role::Tab, ui.is_enabled(), &spec.full_label),
            )
        },
    );
    let (eye_hovered, eye_resp) = tip_interact(
        ui,
        eye_rect,
        id.with("eye"),
        InteractiveSense::Click,
        &eye_tip,
        |ui, resp| {
            (
                resp.hovered(),
                egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &eye_tip),
            )
        },
    );

    if ui.is_rect_visible(tab_rect) {
        let painter = ui.painter();
        let base_bg = if spec.selected {
            pal.highlight
        } else {
            pal.control
        };
        let border_col = if spec.selected {
            pal.indicator
        } else if body_hovered || eye_hovered {
            pal.border_strong
        } else {
            pal.border
        };

        painter.rect_filled(tab_rect, CornerRadius::same(3), base_bg);
        if body_hovered {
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
        if eye_hovered {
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
        let eye_fg = if spec.visible || eye_hovered {
            pal.text_primary
        } else {
            pal.text_muted
        };
        let icon_rect = Rect::from_center_size(eye_rect.center(), Vec2::splat(14.0));
        paint_icon(painter, icon_rect, eye_icon, eye_fg);
    }

    (body_resp.clicked(), eye_resp.clicked())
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
