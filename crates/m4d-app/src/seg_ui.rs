use crate::annotation_list::{AnnotationListEvent, AnnotationListItem, show_annotation_list};
use crate::icons::{Icon, icon_button, toolbar_icon_button};
use crate::seg_tools_ui::show_seg_tool_options;
use crate::theme::{UiPalette, UiSurface, section_heading};
use crate::tooltips::{
    tip_button, tip_button_enabled_min_size, tip_small_button, tip_text_edit_singleline_enabled,
    with_tooltip,
};
use crate::widgets::{labeled_slider_f32, segmented_button, show_color_swatch_popover};
use m4d_annotations::LabelInfo;
use m4d_format::PhysicalUnit;
use m4d_viewer::{ActiveTool, SegToolKind, ViewerCommand, ViewerSession};

pub enum SegUiAction {
    OpenCopyModal(u32),
    ConfirmClearAll(u32),
    ConfirmRemoveChannel(u32),
    MeasureLabel,
    MeasureAllLabels,
    MeasureOverT,
    Error(String),
}

pub fn show_seg_panel(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    active_drag_or_stroke: bool,
    surface: UiSurface,
) -> Option<SegUiAction> {
    let mut action = None;
    let pal = UiPalette::from_visuals(ui.visuals());

    let channels = session.annotations().seg_channels();
    let Some(active_ch_id) = session.annotations().active_seg_channel else {
        if tip_button(
            ui,
            "Add segmentation channel",
            "Create a new segmentation channel",
        )
        .clicked()
        {
            let _ = session.create_seg_channel("Segmentation 1");
        }
        return action;
    };
    let Some(ch) = channels.iter().find(|c| c.id == active_ch_id).cloned() else {
        return action;
    };

    ui.horizontal(|ui| {
        let mut name = ch.name.clone();
        let edit_w = (ui.available_width() - 60.0).max(110.0);
        if tip_text_edit_singleline_enabled(
            ui,
            !ch.read_only,
            &mut name,
            |te| te.desired_width(edit_w),
            "Rename segmentation channel",
        )
        .changed()
            && !name.trim().is_empty()
        {
            let _ = session
                .annotations_mut()
                .rename_seg_channel(ch.id, name.trim());
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ch.read_only {
                with_tooltip(
                    ui.colored_label(pal.warn, "RO"),
                    "Read-only packaged segmentation",
                );
            } else if icon_button(ui, Icon::Trash, 24.0, false, true, "Remove channel").clicked() {
                action = Some(SegUiAction::ConfirmRemoveChannel(ch.id));
            }
            let eye = if ch.visible { Icon::Eye } else { Icon::EyeOff };
            if icon_button(ui, eye, 24.0, ch.visible, true, "Toggle visibility").clicked() {
                let _ =
                    session
                        .annotations_mut()
                        .set_seg_channel_style(ch.id, !ch.visible, ch.opacity);
                session.mark_all_dirty();
            }
        });
    });

    if ch.read_only
        && tip_button(
            ui,
            "Copy to editable...",
            "Create an editable copy of this read-only segmentation channel",
        )
        .clicked()
    {
        action = Some(SegUiAction::OpenCopyModal(ch.id));
    }

    let mut opa = ch.opacity;
    if labeled_slider_f32(
        ui,
        "Opacity",
        &mut opa,
        0.0..=1.0,
        |v| format!("{:.0}%", v * 100.0),
        false,
        "Segmentation overlay opacity",
    ) {
        let _ = session
            .annotations_mut()
            .set_seg_channel_style(ch.id, ch.visible, opa);
        session.mark_all_dirty();
    }

    ui.add_space(4.0);
    ui.separator();
    ui.horizontal(|ui| {
        section_heading(ui, "Labels");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !ch.read_only
                && tip_small_button(
                    ui,
                    "Clear all",
                    "Delete all labels and painted voxels in this channel",
                )
                .clicked()
            {
                action = Some(SegUiAction::ConfirmClearAll(ch.id));
            }
            if !ch.read_only
                && tip_small_button(ui, "Add label", "Create a new segmentation label").clicked()
            {
                let _ = session.annotations_mut().allocate_label(None);
                session.mark_all_dirty();
            }
        });
    });

    let labels: Vec<LabelInfo> = session
        .annotations()
        .seg()
        .and_then(|s| s.list_labels(ch.id).ok())
        .unwrap_or_default();

    let items: Vec<AnnotationListItem> = labels
        .iter()
        .map(|l| AnnotationListItem {
            id: u32::from(l.label_id),
            index_label: format!("#{}", l.label_id),
            name: l.name.clone(),
            color_srgb: l.color_srgb,
            visible: l.visible,
            locked: l.locked,
        })
        .collect();
    let sel_id = Some(u32::from(session.annotations().active_label_id));

    if let Some(ev) = show_annotation_list(ui, &items, sel_id, ch.read_only) {
        match ev {
            AnnotationListEvent::Select(id) => {
                session.annotations_mut().active_label_id = id as u16;
            }
            AnnotationListEvent::ToggleVisible(id) => {
                if let Some(lbl) = labels.iter().find(|l| u32::from(l.label_id) == id) {
                    let _ = session.annotations_mut().set_label_visibility(
                        ch.id,
                        lbl.label_id,
                        !lbl.visible,
                    );
                    session.mark_all_dirty();
                }
            }
            AnnotationListEvent::ToggleLocked(id) => {
                if let Some(mut lbl) = labels.iter().find(|l| u32::from(l.label_id) == id).cloned()
                {
                    lbl.locked = !lbl.locked;
                    let _ = session.annotations_mut().update_label(&lbl);
                }
            }
            AnnotationListEvent::MoveUp(id) => {
                let _ = session.annotations_mut().reorder_label(id as u16, -1);
            }
            AnnotationListEvent::MoveDown(id) => {
                let _ = session.annotations_mut().reorder_label(id as u16, 1);
            }
            AnnotationListEvent::Delete(id) => {
                let _ = session.annotations_mut().delete_label(id as u16);
                session.mark_all_dirty();
            }
        }
    }

    let playing = session.playback().is_playing();
    if let Some(mut active_lbl) = labels
        .iter()
        .find(|l| l.label_id == session.annotations().active_label_id)
        .cloned()
    {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let edit_w = (ui.available_width() - 36.0).max(110.0);
            if tip_text_edit_singleline_enabled(
                ui,
                !ch.read_only,
                &mut active_lbl.name,
                |te| te.desired_width(edit_w),
                "Rename selected label",
            )
            .changed()
            {
                let _ = session.annotations_mut().update_label(&active_lbl);
            }
            if show_color_swatch_popover(
                ui,
                "seg-lbl-color",
                &mut active_lbl.color_srgb,
                !ch.read_only,
            ) {
                let _ = session.annotations_mut().update_label(&active_lbl);
                session.mark_all_dirty();
            }
        });
        if !ch.read_only
            && tip_button_enabled_min_size(
                ui,
                !active_lbl.locked && !playing,
                "Clear label at this timepoint",
                egui::vec2(ui.available_width(), 24.0),
                "Erase all voxels of the selected label at the current timepoint",
            )
            .clicked()
        {
            let t = session.state().timepoint;
            let _ = session
                .annotations_mut()
                .clear_label_at_t(active_lbl.label_id, t);
            session.mark_all_dirty();
        }
    }

    ui.add_space(4.0);
    let measure_busy =
        session.annotations().is_measure_running() || session.annotations().is_seg_job_running();
    let can_measure = !measure_busy && !active_drag_or_stroke;
    let multi_t = session.state().timepoint_count > 1;
    let m_cols = if multi_t { 3.0 } else { 2.0 };
    let m_w = ((ui.available_width() - (m_cols - 1.0) * 4.0) / m_cols).max(48.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if tip_button_enabled_min_size(
            ui,
            can_measure,
            "Measure",
            egui::vec2(m_w, 22.0),
            "Measure the selected segmentation label at this timepoint",
        )
        .clicked()
        {
            action = Some(SegUiAction::MeasureLabel);
        }
        if tip_button_enabled_min_size(
            ui,
            can_measure,
            "Measure All",
            egui::vec2(m_w, 22.0),
            "Measure all labels in this segmentation channel",
        )
        .clicked()
        {
            action = Some(SegUiAction::MeasureAllLabels);
        }
        if multi_t
            && tip_button_enabled_min_size(
                ui,
                can_measure,
                "Over T",
                egui::vec2(m_w, 22.0),
                "Measure the selected segmentation label across all timepoints",
            )
            .clicked()
        {
            action = Some(SegUiAction::MeasureOverT);
        }
    });

    ui.add_space(6.0);
    ui.separator();
    section_heading(ui, "Tools");
    let active_tool = session.state().active_tool;
    let is_paint = matches!(
        active_tool,
        ActiveTool::Seg(
            SegToolKind::PaintBrush | SegToolKind::PaintFill | SegToolKind::ExpandShrink
        )
    );
    let is_erase = matches!(
        active_tool,
        ActiveTool::Seg(SegToolKind::EraseBrush | SegToolKind::EraseFill)
    );
    let (can_undo, can_redo) = session
        .annotations()
        .seg()
        .map(|s| (s.undo_history().can_undo(), s.undo_history().can_redo()))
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
            is_paint,
            !ch.read_only,
            "Paint (Ctrl+Left)",
        )
        .clicked()
            && !is_paint
        {
            session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                SegToolKind::PaintBrush,
            )));
        }
        if toolbar_icon_button(
            ui,
            Icon::Eraser,
            30.0,
            is_erase,
            !ch.read_only,
            "Erase (Ctrl+Left)",
        )
        .clicked()
            && !is_erase
        {
            session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                SegToolKind::EraseBrush,
            )));
        }
        if toolbar_icon_button(
            ui,
            Icon::Pipette,
            30.0,
            active_tool == ActiveTool::Seg(SegToolKind::PickLabel),
            true,
            "Pick label (Ctrl+Left)",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                SegToolKind::PickLabel,
            )));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if toolbar_icon_button(
                ui,
                Icon::Redo,
                30.0,
                false,
                !ch.read_only && can_redo && !active_drag_or_stroke,
                "Redo (Ctrl+Shift+Z)",
            )
            .clicked()
            {
                match session.annotations_mut().redo_seg() {
                    Ok(true) => session.mark_all_dirty(),
                    Ok(false) => {}
                    Err(err) => action = Some(SegUiAction::Error(err.to_string())),
                }
            }
            if toolbar_icon_button(
                ui,
                Icon::Undo,
                30.0,
                false,
                !ch.read_only && can_undo && !active_drag_or_stroke,
                "Undo (Ctrl+Z)",
            )
            .clicked()
            {
                match session.annotations_mut().undo_seg() {
                    Ok(true) => session.mark_all_dirty(),
                    Ok(false) => {}
                    Err(err) => action = Some(SegUiAction::Error(err.to_string())),
                }
            }
        });
    });

    let active_tool = session.state().active_tool;
    if !ch.read_only {
        if matches!(
            active_tool,
            ActiveTool::Seg(
                SegToolKind::PaintBrush | SegToolKind::PaintFill | SegToolKind::ExpandShrink
            )
        ) {
            let sub_w = ((ui.available_width() - 8.0) / 3.0).max(50.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if segmented_button(
                    ui,
                    "Brush",
                    active_tool == ActiveTool::Seg(SegToolKind::PaintBrush),
                    sub_w,
                    "Paint label voxels with a 2D or 3D brush",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                        SegToolKind::PaintBrush,
                    )));
                }
                if segmented_button(
                    ui,
                    "Fill",
                    active_tool == ActiveTool::Seg(SegToolKind::PaintFill),
                    sub_w,
                    "Flood-fill connected voxels by intensity threshold",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                        SegToolKind::PaintFill,
                    )));
                }
                if segmented_button(
                    ui,
                    "Morph",
                    active_tool == ActiveTool::Seg(SegToolKind::ExpandShrink),
                    sub_w,
                    "Expand / Shrink selected label in 3D",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                        SegToolKind::ExpandShrink,
                    )));
                }
            });
        } else if matches!(
            active_tool,
            ActiveTool::Seg(SegToolKind::EraseBrush | SegToolKind::EraseFill)
        ) {
            let sub_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if segmented_button(
                    ui,
                    "Brush",
                    active_tool == ActiveTool::Seg(SegToolKind::EraseBrush),
                    sub_w,
                    "Erase label voxels with a 2D or 3D brush",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                        SegToolKind::EraseBrush,
                    )));
                }
                if segmented_button(
                    ui,
                    "Fill",
                    active_tool == ActiveTool::Seg(SegToolKind::EraseFill),
                    sub_w,
                    "Flood-erase connected label voxels",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
                        SegToolKind::EraseFill,
                    )));
                }
            });
        }

        let cur_t = session.state().timepoint;
        let intensity_labels: Vec<String> = session
            .manifest()
            .channels
            .iter()
            .map(|c| c.label.clone())
            .collect();
        let min_sp = session
            .manifest()
            .effective_spacing_micrometers()
            .into_iter()
            .fold(f64::INFINITY, f64::min)
            .max(1e-4);

        let phys_unit = session
            .state()
            .effective_physical_unit(session.manifest())
            .unwrap_or(PhysicalUnit::Micrometer);
        let active_lbl_editable = labels
            .iter()
            .any(|l| l.label_id == session.annotations().active_label_id && !l.locked);
        show_seg_tool_options(
            ui,
            session,
            &pal,
            active_tool,
            cur_t,
            &intensity_labels,
            min_sp,
            phys_unit,
            active_lbl_editable,
            surface,
        );
    }

    action
}
