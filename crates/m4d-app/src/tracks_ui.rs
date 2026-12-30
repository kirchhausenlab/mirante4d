use crate::annotation_list::{AnnotationListEvent, AnnotationListItem, show_annotation_list};
use crate::icons::{Icon, icon_button, toolbar_icon_button};
use crate::theme::{UiPalette, UiSurface, section_heading};
use crate::tooltips::{
    tip_button, tip_button_enabled_min_size, tip_button_min_size, tip_checkbox, tip_small_button,
    tip_text_edit_singleline,
};
use crate::widgets::{
    labeled_slider_f32, labeled_slider_u32, segmented_button, show_color_swatch_popover,
};
use egui::RichText;
use m4d_annotations::TrackRecord;
use m4d_viewer::{ActiveTool, TrackToolKind, ViewerCommand, ViewerSession};

pub enum TracksUiAction {
    OpenImportFromSegModal,
    ImportCsv,
    ConfirmClearAll(u32),
    ConfirmRemoveChannel(u32),
    Error(String),
}

pub fn show_tracks_panel(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    surface: UiSurface,
) -> Option<TracksUiAction> {
    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());

    let channels = session.annotations().track_channels();
    let Some(active_ch_id) = session.annotations().active_track_channel else {
        ui.horizontal(|ui| {
            if tip_button(ui, "Add tracks channel", "Create a new tracks channel").clicked() {
                let _ = session.create_track_channel("Tracks 1");
            }
            if surface == UiSurface::Desktop
                && tip_button(ui, "Import CSV", "Import tracks from a CSV file").clicked()
            {
                action = Some(TracksUiAction::ImportCsv);
            }
        });
        return action;
    };
    let Some(mut ch) = channels.iter().find(|c| c.id == active_ch_id).cloned() else {
        return action;
    };

    ui.horizontal(|ui| {
        let edit_w = (ui.available_width() - 60.0).max(110.0);
        if tip_text_edit_singleline(
            ui,
            &mut ch.name,
            |te| te.desired_width(edit_w),
            "Rename tracks channel",
        )
        .changed()
            && !ch.name.trim().is_empty()
            && let Some(tracks) = session.annotations_mut().tracks_mut()
        {
            let _ = tracks.rename_channel(ch.id, ch.name.trim());
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icon_button(ui, Icon::Trash, 24.0, false, true, "Remove channel").clicked() {
                action = Some(TracksUiAction::ConfirmRemoveChannel(ch.id));
            }
            let eye = if ch.visible { Icon::Eye } else { Icon::EyeOff };
            if icon_button(ui, eye, 24.0, ch.visible, true, "Toggle visibility").clicked() {
                ch.visible = !ch.visible;
                if let Some(tracks) = session.annotations_mut().tracks_mut() {
                    let _ = tracks.update_channel_style(&ch);
                }
                session.mark_all_dirty();
            }
        });
    });

    ui.add_space(4.0);
    ui.separator();
    ui.horizontal(|ui| {
        section_heading(ui, "Objects");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if tip_small_button(ui, "Clear all", "Delete all objects in this tracks channel")
                .clicked()
            {
                action = Some(TracksUiAction::ConfirmClearAll(ch.id));
            }
            if tip_small_button(ui, "Add object", "Create a new tracked object").clicked()
                && let Some(tracks) = session.annotations_mut().tracks_mut()
                && let Ok(tr) = tracks.create_track(ch.id, None, None)
            {
                session.annotations_mut().active_track_id = Some(tr.id);
                session.mark_all_dirty();
            }
        });
    });

    let track_list: Vec<TrackRecord> = session
        .annotations()
        .tracks()
        .and_then(|t| t.list_tracks(ch.id).ok())
        .unwrap_or_default();

    let items: Vec<AnnotationListItem> = track_list
        .iter()
        .map(|tr| AnnotationListItem {
            id: tr.id,
            index_label: format!("#{}", tr.id),
            name: tr.name.clone(),
            color_srgb: tr.color_override.unwrap_or(ch.color_srgb),
            visible: tr.visible,
            locked: tr.locked,
        })
        .collect();

    if let Some(ev) = show_annotation_list(ui, &items, session.annotations().active_track_id, false)
    {
        match ev {
            AnnotationListEvent::Select(id) => {
                session.annotations_mut().active_track_id = Some(id);
            }
            AnnotationListEvent::ToggleVisible(id) => {
                if let Some(mut tr) = track_list.iter().find(|t| t.id == id).cloned() {
                    tr.visible = !tr.visible;
                    if let Some(tracks) = session.annotations_mut().tracks_mut() {
                        let _ = tracks.update_track_metadata(&tr);
                    }
                    session.mark_all_dirty();
                }
            }
            AnnotationListEvent::ToggleLocked(id) => {
                if let Some(mut tr) = track_list.iter().find(|t| t.id == id).cloned() {
                    tr.locked = !tr.locked;
                    if let Some(tracks) = session.annotations_mut().tracks_mut() {
                        let _ = tracks.update_track_metadata(&tr);
                    }
                }
            }
            AnnotationListEvent::MoveUp(id) => {
                if let Some(tracks) = session.annotations_mut().tracks_mut() {
                    let _ = tracks.reorder_track(ch.id, id, -1);
                }
            }
            AnnotationListEvent::MoveDown(id) => {
                if let Some(tracks) = session.annotations_mut().tracks_mut() {
                    let _ = tracks.reorder_track(ch.id, id, 1);
                }
            }
            AnnotationListEvent::Delete(id) => {
                if let Some(tracks) = session.annotations_mut().tracks_mut() {
                    match tracks.delete_track(id) {
                        Ok(_) => {
                            let ann = session.annotations_mut();
                            if ann.active_track_id == Some(id) {
                                ann.active_track_id =
                                    track_list.iter().find(|t| t.id != id).map(|t| t.id);
                            }
                            if ann.hovered_track_id == Some(id) {
                                ann.hovered_track_id = None;
                            }
                            if ann.drag_track_override.is_some_and(|(tid, _, _)| tid == id) {
                                ann.drag_track_override = None;
                            }
                            session.mark_all_dirty();
                        }
                        Err(err) => {
                            action = Some(TracksUiAction::Error(err.to_string()));
                        }
                    }
                }
            }
        }
    }

    let hovered_txt = session
        .annotations()
        .hovered_track_id
        .and_then(|htid| session.annotations().track_record(htid))
        .map(|rec| format!("Hovered: #{} {}", rec.id, rec.name))
        .unwrap_or_else(|| "Hovered: --".to_string());
    ui.label(RichText::new(hovered_txt).size(11.5).color(pal.text_muted));

    if let Some(sel_tid) = session.annotations().active_track_id
        && let Some(mut tr) = track_list.iter().find(|t| t.id == sel_tid).cloned()
    {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let edit_w = (ui.available_width() - 36.0).max(110.0);
            if tip_text_edit_singleline(
                ui,
                &mut tr.name,
                |te| te.desired_width(edit_w),
                "Rename selected track object",
            )
            .changed()
                && let Some(tracks) = session.annotations_mut().tracks_mut()
            {
                let _ = tracks.update_track_metadata(&tr);
            }
            let mut col = tr.color_override.unwrap_or(ch.color_srgb);
            if show_color_swatch_popover(ui, "track-obj-color", &mut col, true) {
                tr.color_override = Some(col);
                if let Some(tracks) = session.annotations_mut().tracks_mut() {
                    let _ = tracks.update_track_metadata(&tr);
                }
                session.mark_all_dirty();
            }
        });
        let cur_t = session.state().timepoint;
        if surface == UiSurface::Desktop {
            let half_w = ((ui.available_width() - 4.0) * 0.5).max(70.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if tip_button_enabled_min_size(
                    ui,
                    !tr.locked,
                    "+ Point at Cursor",
                    egui::vec2(half_w, 24.0),
                    "Add or move this object's point to the current 3D slice cursor at this timepoint",
                )
                .clicked()
                {
                    let c = session.state().slices.cursor_world;
                    if let Some(tracks) = session.annotations_mut().tracks_mut() {
                        let _ = tracks.set_point(tr.id, cur_t, [c.x, c.y, c.z]);
                    }
                    session.mark_all_dirty();
                }
                if tip_button_enabled_min_size(
                    ui,
                    !tr.locked,
                    "Clear at T",
                    egui::vec2(half_w, 24.0),
                    "Clear object at this timepoint",
                )
                .clicked()
                {
                    if let Some(tracks) = session.annotations_mut().tracks_mut() {
                        let _ = tracks.delete_point(tr.id, cur_t);
                    }
                    session.mark_all_dirty();
                }
            });
        } else if tip_button_enabled_min_size(
            ui,
            !tr.locked,
            "Clear at T",
            egui::vec2(ui.available_width(), 24.0),
            "Clear object at this timepoint",
        )
        .clicked()
        {
            if let Some(tracks) = session.annotations_mut().tracks_mut() {
                let _ = tracks.delete_point(tr.id, cur_t);
            }
            session.mark_all_dirty();
        }
    }

    ui.add_space(6.0);
    ui.separator();
    section_heading(ui, "Tools");
    let active_tool = session.state().active_tool;
    let is_place_edit = matches!(
        active_tool,
        ActiveTool::Track(TrackToolKind::Place | TrackToolKind::Edit)
    );
    let drag_active = session.annotations().drag_track_override.is_some();
    let (can_undo, can_redo) = session
        .annotations()
        .tracks()
        .map(|t| (t.can_undo() && !drag_active, t.can_redo() && !drag_active))
        .unwrap_or((false, false));

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        if toolbar_icon_button(
            ui,
            Icon::Hand,
            30.0,
            active_tool == ActiveTool::Hand,
            true,
            "Hand (navigate)",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Hand));
        }
        if toolbar_icon_button(
            ui,
            Icon::Brush,
            30.0,
            is_place_edit,
            true,
            "Place / Edit point (Ctrl+Left)",
        )
        .clicked()
            && !is_place_edit
        {
            session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
                TrackToolKind::Place,
            )));
        }
        if toolbar_icon_button(
            ui,
            Icon::Eraser,
            30.0,
            active_tool == ActiveTool::Track(TrackToolKind::Erase),
            true,
            "Erase point (Ctrl+Left)",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
                TrackToolKind::Erase,
            )));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if toolbar_icon_button(ui, Icon::Redo, 30.0, false, can_redo, "Redo (Ctrl+Shift+Z)")
                .clicked()
            {
                match session.annotations_mut().redo_tracks() {
                    Ok(true) => session.mark_all_dirty(),
                    Ok(false) => {}
                    Err(err) => action = Some(TracksUiAction::Error(err.to_string())),
                }
            }
            if toolbar_icon_button(ui, Icon::Undo, 30.0, false, can_undo, "Undo (Ctrl+Z)").clicked()
            {
                match session.annotations_mut().undo_tracks() {
                    Ok(true) => session.mark_all_dirty(),
                    Ok(false) => {}
                    Err(err) => action = Some(TracksUiAction::Error(err.to_string())),
                }
            }
        });
    });

    let active_tool = session.state().active_tool;
    if matches!(
        active_tool,
        ActiveTool::Track(TrackToolKind::Place | TrackToolKind::Edit)
    ) {
        let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if segmented_button(
                ui,
                "Place",
                active_tool == ActiveTool::Track(TrackToolKind::Place),
                half_w,
                "Place a new track point with Ctrl+Left click",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
                    TrackToolKind::Place,
                )));
            }
            if segmented_button(
                ui,
                "Edit",
                active_tool == ActiveTool::Track(TrackToolKind::Edit),
                half_w,
                "Drag existing track points with Ctrl+Left drag",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Track(
                    TrackToolKind::Edit,
                )));
            }
        });
    }

    ui.add_space(6.0);
    ui.separator();
    section_heading(ui, "Display");
    let mut style_ch = false;
    ui.horizontal(|ui| {
        style_ch |= tip_checkbox(
            ui,
            &mut ch.override_color,
            "Override color",
            "Use one shared color for all objects in this tracks channel",
        )
        .changed();
        if ch.override_color {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                style_ch |=
                    show_color_swatch_popover(ui, "track-ch-color", &mut ch.color_srgb, true);
            });
        }
    });

    let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if segmented_button(
            ui,
            "All past",
            ch.all_past,
            half_w,
            "Show complete trajectory history up to the current timepoint",
        )
        .clicked()
        {
            ch.all_past = true;
            style_ch = true;
        }
        if segmented_button(
            ui,
            "Tail",
            !ch.all_past,
            half_w,
            "Show only a fixed number of trailing frames",
        )
        .clicked()
        {
            ch.all_past = false;
            style_ch = true;
        }
    });
    if !ch.all_past {
        let mut tail = ch.trail_length;
        if labeled_slider_u32(
            ui,
            "Tail frames",
            &mut tail,
            0..=200,
            |v| format!("{v}"),
            "Number of previous timepoints included in the track tail",
        ) {
            ch.trail_length = tail;
            style_ch = true;
        }
    }
    style_ch |= tip_checkbox(
        ui,
        &mut ch.show_past_centroids,
        "Show past centroids",
        "Draw markers at previous track positions along the trail",
    )
    .changed();

    let min_sp = session
        .manifest()
        .effective_spacing_micrometers()
        .into_iter()
        .fold(f64::INFINITY, f64::min)
        .max(1e-4) as f32;
    let r_min = (min_sp * 0.1).max(0.01);
    let r_max = (min_sp * 15.0).max(r_min * 10.0);
    let mut pr = ch.point_radius.clamp(r_min, r_max);
    if labeled_slider_f32(
        ui,
        "Sphere radius",
        &mut pr,
        r_min..=r_max,
        |v| format!("{v:.2}"),
        false,
        "Radius of rendered track centroid spheres",
    ) {
        ch.point_radius = pr;
        style_ch = true;
    }

    let mut lw = ch.line_width;
    if labeled_slider_f32(
        ui,
        "Line width",
        &mut lw,
        0.5..=6.0,
        |v| format!("{v:.1} px"),
        false,
        "Stroke thickness of rendered track trajectories",
    ) {
        ch.line_width = lw;
        style_ch = true;
    }

    if style_ch {
        if let Some(tracks) = session.annotations_mut().tracks_mut() {
            let _ = tracks.update_channel_style(&ch);
        }
        session.mark_all_dirty();
    }

    if surface == UiSurface::Desktop && !session.annotations().seg_channels().is_empty() {
        ui.add_space(6.0);
        ui.separator();
        if tip_button_min_size(
            ui,
            "Import from segmentation...",
            egui::vec2(ui.available_width(), 24.0),
            "Generate object tracks from segmentation label centroids over time",
        )
        .clicked()
        {
            action = Some(TracksUiAction::OpenImportFromSegModal);
        }
    }

    action
}
