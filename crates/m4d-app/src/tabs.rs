use crate::app::SidebarTab;
use crate::close_modal::TabUnsavedFlags;
use crate::config::ThemeMode;
use crate::icons::{Icon, icon_button, paint_icon, toolbar_icon_button};
use crate::import_state::ImportWizardState;
use crate::resource_ui::{
    ResourceViewData, memory_popup_id, resources_popup_id, show_resource_popover_button,
    show_resource_usage_block,
};
use crate::start_ui::OpenDatasetState;
use crate::theme::{UiPalette, section_heading, semibold_family};
use crate::viewer_bar::{measure_text_width, truncate_to_width};
use crate::widgets::show_memory_controls;
use egui::{
    Align, Align2, CornerRadius, FontId, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, UiBuilder,
    Vec2,
};
use m4d_format::TempPackageGuard;
use m4d_viewer::{MemoryBudgets, ParkedSession, ViewerSession};
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

pub(crate) enum TabContent {
    Start {
        open_dataset: Option<OpenDatasetState>,
        import_wizard: Box<ImportWizardState>,
    },
    ActiveDataset {
        canonical_path: PathBuf,
        dataset_name: String,
        package_id: Uuid,
        temp_guard: Option<TempPackageGuard>,
        suggested_save_dir: Option<PathBuf>,
    },
    DormantDataset {
        canonical_path: PathBuf,
        parked: Box<ParkedSession>,
        sidebar_tab: SidebarTab,
        temp_guard: Option<TempPackageGuard>,
        suggested_save_dir: Option<PathBuf>,
    },
}

pub(crate) struct TabEntry {
    pub id: u64,
    pub content: TabContent,
}

impl TabEntry {
    pub(crate) fn new_start(id: u64) -> Self {
        Self {
            id,
            content: TabContent::Start {
                open_dataset: None,
                import_wizard: Box::new(ImportWizardState::default()),
            },
        }
    }

    pub(crate) fn title(&self) -> String {
        match &self.content {
            TabContent::Start { import_wizard, .. } => {
                if import_wizard.open {
                    "Set up dataset".to_string()
                } else {
                    "New Tab".to_string()
                }
            }
            TabContent::ActiveDataset { dataset_name, .. } => dataset_name.clone(),
            TabContent::DormantDataset { parked, .. } => parked.dataset_name.clone(),
        }
    }

    pub(crate) fn is_preprocessing(&self) -> bool {
        match &self.content {
            TabContent::Start { import_wizard, .. } => import_wizard.running.is_some(),
            _ => false,
        }
    }

    pub(crate) fn has_pending_warnings(&self) -> bool {
        match &self.content {
            TabContent::Start { import_wizard, .. } => import_wizard.pending_warnings.is_some(),
            _ => false,
        }
    }

    pub(crate) fn is_temporary(&self) -> bool {
        match &self.content {
            TabContent::ActiveDataset { temp_guard, .. }
            | TabContent::DormantDataset { temp_guard, .. } => temp_guard.is_some(),
            TabContent::Start { .. } => false,
        }
    }

    pub(crate) fn unsaved_flags(&self, active_session: Option<&ViewerSession>) -> TabUnsavedFlags {
        match &self.content {
            TabContent::Start { .. } => TabUnsavedFlags::default(),
            TabContent::ActiveDataset { temp_guard, .. } => TabUnsavedFlags {
                is_temp: temp_guard.is_some(),
                seg_dirty: active_session.is_some_and(|s| s.annotations().has_unsaved_seg()),
                tracks_dirty: active_session.is_some_and(|s| s.annotations().has_unsaved_tracks()),
                rois_dirty: active_session.is_some_and(|s| s.annotations().has_unsaved_rois()),
            },
            TabContent::DormantDataset {
                parked, temp_guard, ..
            } => TabUnsavedFlags {
                is_temp: temp_guard.is_some(),
                seg_dirty: parked.has_unsaved_seg(),
                tracks_dirty: parked.has_unsaved_tracks(),
                rois_dirty: parked.has_unsaved_rois(),
            },
        }
    }

    pub(crate) fn has_unsaved_changes(&self, active_session: Option<&ViewerSession>) -> bool {
        self.unsaved_flags(active_session).any_annotations()
    }

    pub(crate) fn matches_dataset(&self, canonical: &Path, pkg_id: Option<Uuid>) -> bool {
        match &self.content {
            TabContent::Start { .. } => false,
            TabContent::ActiveDataset {
                canonical_path,
                package_id,
                ..
            } => canonical_path == canonical || pkg_id.is_some_and(|id| id == *package_id),
            TabContent::DormantDataset {
                canonical_path,
                parked,
                ..
            } => canonical_path == canonical || pkg_id.is_some_and(|id| id == parked.package_id),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabBarAction {
    Select(usize),
    Close(usize),
    NewTab,
    Reorder { from: usize, to: usize },
}

pub(crate) struct TabBarOutput {
    pub action: Option<TabBarAction>,
    pub telemetry_open: bool,
    pub popup_state_changed: bool,
    pub updated_budgets: Option<(MemoryBudgets, bool)>,
    pub toggle_theme: bool,
    pub esc_consumed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingTabOp {
    SwitchTo(u64),
    NewTab,
    OpenInNewTab(PathBuf),
    CloseTab(u64),
    QuitApp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TabConfirmReason {
    CancelPreprocessing,
    DiscardPendingPackage,
    CancelFill,
    CancelMorph,
    ClearUndoRedo,
    UnsavedWork,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TabConfirmModal {
    pub op: PendingTabOp,
    pub reason: TabConfirmReason,
}

#[derive(Debug, Clone)]
pub(crate) struct DuplicateNotice {
    pub dataset_name: String,
    pub existing_tab_id: u64,
}

#[derive(Clone, Copy)]
struct TabDragState {
    tab_id: u64,
    press_x: f32,
    last_x: f32,
    active: bool,
    canceled: bool,
}

struct TabMetrics {
    base_title: String,
    label: String,
    label_w: f32,
    tab_w: f32,
    is_active: bool,
    is_temp: bool,
}

pub(crate) fn canonical_or_raw(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn show_tab_bar(
    ui: &mut egui::Ui,
    tabs: &[TabEntry],
    active_idx: usize,
    active_session: Option<&ViewerSession>,
    theme: ThemeMode,
    auto_memory: bool,
    resources: &ResourceViewData,
    pal: &UiPalette,
) -> TabBarOutput {
    let mut action = None;
    let mut updated_budgets = None;
    let mut toggle_theme = false;
    let mut drag_canceled_by_esc = false;

    let res_id = resources_popup_id();
    let mem_id = memory_popup_id();
    let res_was_open = egui::Popup::is_id_open(ui.ctx(), res_id);
    let mem_was_open = egui::Popup::is_id_open(ui.ctx(), mem_id);

    let (primary_pressed, primary_down, pointer_pos, esc_pressed, window_lost_focus, dt) = ui
        .input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.latest_pos(),
                i.key_pressed(egui::Key::Escape),
                !i.focused
                    || i.events
                        .iter()
                        .any(|e| matches!(e, egui::Event::WindowFocused(false))),
                i.stable_dt.clamp(0.0, 0.05),
            )
        });

    let drag_state_id = egui::Id::unique("dataset-tab-drag");
    let mut drag: Option<TabDragState> = ui.ctx().data_mut(|d| d.get_temp(drag_state_id));
    if let Some(st) = drag
        && (!ui.is_enabled()
            || window_lost_focus
            || tabs.len() <= 1
            || !tabs.iter().any(|t| t.id == st.tab_id))
    {
        drag = None;
    }
    if let Some(st) = drag.as_mut()
        && ui.is_enabled()
        && esc_pressed
        && st.active
    {
        st.canceled = true;
        st.active = false;
        drag_canceled_by_esc = true;
    }

    let tab_h = 26.0;
    let row_h = 28.0;
    let close_w = 22.0;
    let tab_gap = 4.0;
    let label_font = FontId::new(12.0, semibold_family());

    let row_w = ui.available_width().max(160.0);
    let (_, row_rect) = ui.allocate_space(Vec2::new(row_w, row_h));
    let item_top = row_rect.center().y - tab_h * 0.5;

    let mut specs = Vec::with_capacity(tabs.len());
    let mut tabs_actual_w = 0.0f32;
    for (idx, tab) in tabs.iter().enumerate() {
        let is_active = idx == active_idx;
        let is_temp = tab.is_temporary();
        let dirty = tab.has_unsaved_changes(if is_active { active_session } else { None });
        let base_title = tab.title();
        let label = if tab.is_preprocessing() {
            format!("{base_title} …")
        } else if dirty {
            format!("{base_title}*")
        } else {
            base_title.clone()
        };
        let reserve_str = match &tab.content {
            TabContent::ActiveDataset { .. } | TabContent::DormantDataset { .. } => {
                format!("{base_title}*")
            }
            TabContent::Start { .. } => label.clone(),
        };
        let temp_icon_w = if is_temp { 15.0 } else { 0.0 };
        let label_w = measure_text_width(ui.painter(), &reserve_str, &label_font)
            .max(measure_text_width(ui.painter(), &label, &label_font))
            .clamp(42.0, 180.0);
        let tab_w = (9.0 + temp_icon_w + label_w + 4.0 + close_w).ceil();
        if idx > 0 {
            tabs_actual_w += tab_gap;
        }
        tabs_actual_w += tab_w;
        specs.push(TabMetrics {
            base_title,
            label,
            label_w,
            tab_w,
            is_active,
            is_temp,
        });
    }

    let right_w = 26.0 * 3.0 + 4.0 * 2.0;
    let plus_w = 26.0;
    let plus_gap = 4.0;
    let tabs_budget_w = (row_rect.width() - right_w - 8.0).max(60.0);
    let max_strip_w = (tabs_budget_w - plus_w - plus_gap).max(32.0);
    let strip_w = (tabs_actual_w + 1.0).min(max_strip_w);
    let overflows = tabs_actual_w > max_strip_w + 0.5;
    let max_scroll = (tabs_actual_w - strip_w).max(0.0);

    let strip_rect = Rect::from_min_size(
        Pos2::new(row_rect.left(), item_top),
        Vec2::new(strip_w, tab_h),
    );
    let plus_rect = Rect::from_min_size(
        Pos2::new(row_rect.left() + strip_w + plus_gap, item_top),
        Vec2::new(plus_w, tab_h),
    );
    let right_rect = Rect::from_min_size(
        Pos2::new(row_rect.right() - right_w, item_top),
        Vec2::new(right_w, tab_h),
    );

    let last_active_id_key = egui::Id::unique("dataset-tab-last-active");
    let active_tab_id = tabs.get(active_idx).map(|t| t.id);
    let prev_active_tab_id: Option<u64> = ui.ctx().data_mut(|d| d.get_temp(last_active_id_key));
    let reveal_active = active_tab_id.is_some() && active_tab_id != prev_active_tab_id;
    if let Some(id) = active_tab_id {
        ui.ctx().data_mut(|d| d.insert_temp(last_active_id_key, id));
    }

    let drag_suppress_tooltips = drag.is_some_and(|st| st.active || st.canceled);
    let mut tab_rects: Vec<(usize, u64, Rect)> = Vec::with_capacity(tabs.len());
    let mut clicked_select: Option<usize> = None;

    let mut strip_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("dataset-tabs-strip")
            .max_rect(strip_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    strip_ui.set_clip_rect(strip_rect.intersect(ui.clip_rect()));

    let mut scroll = egui::ScrollArea::horizontal()
        .id_salt("dataset-tab-strip")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .scroll_source(egui::scroll_area::ScrollSource::MOUSE_WHEEL)
        .animated(false)
        .min_scrolled_width(0.0)
        .max_width(strip_w)
        .auto_shrink([false, false]);
    if !overflows {
        scroll = scroll.horizontal_scroll_offset(0.0);
    }

    scroll.show_viewport(&mut strip_ui, |ui, viewport| {
        ui.spacing_mut().item_spacing.x = tab_gap;
        for (idx, (tab, spec)) in tabs.iter().zip(specs.iter()).enumerate() {
            let (_, tab_rect) = ui.allocate_space(Vec2::new(spec.tab_w, tab_h));
            tab_rects.push((idx, tab.id, tab_rect));
            if reveal_active && spec.is_active {
                ui.scroll_to_rect(tab_rect, None);
            }

            let id = ui.scope_id().with(("dataset-tab", tab.id));
            let close_rect = Rect::from_min_max(
                Pos2::new(tab_rect.right() - close_w, tab_rect.top()),
                tab_rect.max,
            );
            let body_rect = Rect::from_min_max(
                tab_rect.min,
                Pos2::new(close_rect.left(), tab_rect.bottom()),
            );

            let body_resp = ui.interact(body_rect, id.with("body"), Sense::click_and_drag());
            body_resp
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Tab, true, &spec.base_title));
            let close_tip = format!("Close {}", spec.base_title);
            let close_resp = ui.interact(close_rect, id.with("close"), Sense::click());
            close_resp
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &close_tip));

            if ui.is_enabled()
                && tabs.len() > 1
                && primary_pressed
                && primary_down
                && body_resp.is_pointer_button_down_on()
                && let Some(pos) = pointer_pos
            {
                drag = Some(TabDragState {
                    tab_id: tab.id,
                    press_x: pos.x,
                    last_x: pos.x,
                    active: false,
                    canceled: false,
                });
            }

            let is_dragged = drag.is_some_and(|st| st.active && st.tab_id == tab.id);
            if ui.is_rect_visible(tab_rect) {
                let painter = ui.painter();
                let bg = if is_dragged {
                    pal.highlight
                } else if spec.is_active && body_resp.hovered() {
                    pal.highlight_hover
                } else if spec.is_active {
                    pal.highlight
                } else if body_resp.hovered() {
                    pal.control_hover
                } else {
                    pal.control
                };
                let border = if spec.is_active || is_dragged {
                    pal.indicator
                } else if body_resp.hovered() || close_resp.hovered() {
                    pal.border_strong
                } else {
                    pal.border
                };
                painter.rect_filled(tab_rect, CornerRadius::same(3), bg);
                if close_resp.hovered() && !drag_suppress_tooltips {
                    let close_bg = if spec.is_active {
                        pal.highlight_hover
                    } else {
                        pal.control_hover
                    };
                    painter.rect_filled(
                        close_rect.shrink2(Vec2::new(1.0, 1.0)),
                        CornerRadius::same(2),
                        close_bg,
                    );
                }
                painter.rect_stroke(
                    tab_rect,
                    CornerRadius::same(3),
                    Stroke::new(1.0, border),
                    StrokeKind::Inside,
                );
                if spec.is_active {
                    let bar = Rect::from_min_max(
                        Pos2::new(tab_rect.left() + 1.0, tab_rect.bottom() - 2.0),
                        Pos2::new(tab_rect.right() - 1.0, tab_rect.bottom()),
                    );
                    painter.rect_filled(bar, 0.0, pal.indicator);
                }
                let temp_icon_w = if spec.is_temp { 15.0 } else { 0.0 };
                if spec.is_temp {
                    paint_icon(
                        painter,
                        Rect::from_center_size(
                            Pos2::new(tab_rect.left() + 13.0, tab_rect.center().y),
                            Vec2::splat(11.0),
                        ),
                        Icon::Temp,
                        pal.warn,
                    );
                }
                let (shown, _) = truncate_to_width(painter, &spec.label, &label_font, spec.label_w);
                let txt_left = tab_rect.left() + 9.0 + temp_icon_w;
                let txt_rect = Rect::from_min_max(
                    Pos2::new(txt_left, tab_rect.top()),
                    Pos2::new(txt_left + spec.label_w + 1.0, tab_rect.bottom()),
                );
                let fg = if spec.is_active || body_resp.hovered() {
                    pal.text_primary
                } else {
                    pal.text_secondary
                };
                ui.painter_at(txt_rect).text(
                    Pos2::new(txt_rect.left(), tab_rect.center().y),
                    Align2::LEFT_CENTER,
                    &shown,
                    label_font.clone(),
                    fg,
                );
                let close_fg = if close_resp.hovered() && !drag_suppress_tooltips {
                    pal.text_primary
                } else {
                    pal.text_muted
                };
                paint_icon(
                    painter,
                    Rect::from_center_size(close_rect.center(), Vec2::splat(10.0)),
                    Icon::Close,
                    close_fg,
                );
            }

            let hover_tip = if spec.is_temp {
                format!("{} (Temporary)", spec.base_title)
            } else {
                spec.base_title.clone()
            };
            let body_clicked = if drag_suppress_tooltips {
                body_resp.clicked()
            } else {
                body_resp.on_hover_text(hover_tip).clicked()
            };
            if body_clicked && !spec.is_active {
                clicked_select = Some(idx);
            }
            let close_clicked = if drag_suppress_tooltips {
                close_resp.clicked()
            } else {
                close_resp.on_hover_text(close_tip).clicked()
            };
            if close_clicked {
                action = Some(TabBarAction::Close(idx));
            }
        }

        if let Some(st) = drag.as_mut() {
            if let Some(pos) = pointer_pos {
                st.last_x = pos.x;
            }
            if !st.canceled && (st.last_x - st.press_x).abs() >= 5.0 {
                st.active = true;
            }
            if st.active && primary_down && overflows {
                let cur_offset = viewport.min.x;
                if st.last_x <= strip_rect.left() + 24.0 && cur_offset > 0.5 {
                    ui.scroll_with_delta(Vec2::new(220.0 * dt, 0.0));
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                } else if st.last_x >= strip_rect.right() - 24.0 && cur_offset < max_scroll - 0.5 {
                    ui.scroll_with_delta(Vec2::new(-220.0 * dt, 0.0));
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                }
            }
        }
    });

    let drag_was_active_or_canceled = drag.is_some_and(|st| st.active || st.canceled);
    if let Some(st) = drag {
        let from_opt = tab_rects
            .iter()
            .find(|(_, id, _)| *id == st.tab_id)
            .map(|(i, _, _)| *i);
        if let Some(from) = from_opt {
            let slot_x = st.last_x.clamp(strip_rect.left(), strip_rect.right());
            let slot = tab_rects
                .iter()
                .filter(|(_, _, r)| r.center().x < slot_x)
                .count();
            let to = if slot == from || slot == from + 1 {
                from
            } else if from < slot {
                slot - 1
            } else {
                slot
            };
            if st.active && primary_down && to != from && !tab_rects.is_empty() {
                let raw_x = if slot == 0 {
                    tab_rects[0].2.left()
                } else if slot >= tab_rects.len() {
                    tab_rects[tab_rects.len() - 1].2.right()
                } else {
                    (tab_rects[slot - 1].2.right() + tab_rects[slot].2.left()) * 0.5
                };
                let bar_x = raw_x.clamp(strip_rect.left() + 1.0, strip_rect.right() - 1.0);
                ui.painter_at(strip_rect).line_segment(
                    [
                        Pos2::new(bar_x, strip_rect.top() + 2.0),
                        Pos2::new(bar_x, strip_rect.bottom() - 2.0),
                    ],
                    Stroke::new(2.0, pal.indicator),
                );
            }
            if !primary_down {
                if st.active && to != from {
                    action = Some(TabBarAction::Reorder { from, to });
                }
                drag = None;
            }
        } else if !primary_down {
            drag = None;
        }
    }

    if action.is_none()
        && let Some(idx) = clicked_select
        && !drag_was_active_or_canceled
    {
        action = Some(TabBarAction::Select(idx));
    }

    ui.ctx().data_mut(|d| {
        if let Some(st) = drag {
            d.insert_temp(drag_state_id, st);
        } else {
            d.remove::<TabDragState>(drag_state_id);
        }
    });

    let mut plus_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("dataset-tabs-plus")
            .max_rect(plus_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    plus_ui.set_clip_rect(plus_rect.intersect(ui.clip_rect()));
    if toolbar_icon_button(&mut plus_ui, Icon::Plus, tab_h, false, true, "New tab").clicked() {
        action = Some(TabBarAction::NewTab);
    }

    let mut global_ui = ui.new_child(
        UiBuilder::new()
            .id_salt("dataset-tabs-global")
            .max_rect(right_rect)
            .layout(Layout::left_to_right(Align::Center)),
    );
    global_ui.set_clip_rect(right_rect.intersect(ui.clip_rect()));
    global_ui.spacing_mut().item_spacing.x = 4.0;

    let res_open = show_resource_popover_button(&mut global_ui, res_id, resources, tab_h);

    let mem_is_open = egui::Popup::is_id_open(global_ui.ctx(), mem_id);
    let mem_resp = icon_button(
        &mut global_ui,
        Icon::Settings,
        tab_h,
        mem_is_open,
        true,
        "Memory settings",
    );
    egui::Popup::from_toggle_button_response(&mem_resp)
        .id(mem_id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let popup_w = 360.0_f32.min((ui.ctx().content_rect().width() - 32.0).max(220.0));
            ui.set_width(popup_w);
            section_heading(ui, "Memory");
            ui.add_space(4.0);
            let mut budgets = resources.budgets;
            let mut auto = auto_memory;
            if show_memory_controls(ui, &mut budgets, &mut auto, resources.detected_vram) {
                updated_budgets = Some((budgets, auto));
            }
            ui.add_space(6.0);
            show_resource_usage_block(ui, resources);
        });
    let mem_open = egui::Popup::is_id_open(global_ui.ctx(), mem_id);

    let (theme_icon, theme_tip) = match theme {
        ThemeMode::Dark => (Icon::Sun, "Switch to light theme"),
        ThemeMode::Light => (Icon::Moon, "Switch to dark theme"),
    };
    if icon_button(&mut global_ui, theme_icon, tab_h, false, true, theme_tip).clicked() {
        toggle_theme = true;
    }

    let telemetry_open = res_open || mem_open;
    let popup_state_changed = (res_was_open != res_open) || (mem_was_open != mem_open);
    let esc_consumed = esc_pressed && (res_was_open || mem_was_open || drag_canceled_by_esc);

    TabBarOutput {
        action,
        telemetry_open,
        popup_state_changed,
        updated_budgets,
        toggle_theme,
        esc_consumed,
    }
}
