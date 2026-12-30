pub(crate) use crate::focus_2d::{
    FOCUS_COLOR, FOCUS_HOVER_COLOR, min_axis_span_norm, shift_axis_bounds,
};
pub use crate::focus_2d::{
    clear_focus_2d_drag, draw_focus_2d_overlay, handle_focus_2d_input, is_axis_aligned_slice,
};
use crate::resource_ui::format_bytes;
use crate::theme::{UiPalette, section_heading};
use crate::tooltips::tip_drag_value;
use crate::widgets::{segmented_button, show_dual_range_slider};
use egui::RichText;
use m4d_viewer::{ActiveTool, ViewerCommand, ViewerSession};

pub fn show_focus_section(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    atlas_slot_capacity: usize,
) {
    let pal = UiPalette::from_visuals(ui.visuals());
    section_heading(ui, "Focus View");

    let focus = session.state().focus_roi;
    let editing = session.state().active_tool == ActiveTool::FocusBox;
    let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if segmented_button(
            ui,
            "Edit ROI",
            editing,
            half_w,
            "Draw or resize the Focus View region in viewports",
        )
        .clicked()
        {
            let next = if editing {
                ActiveTool::Hand
            } else {
                ActiveTool::FocusBox
            };
            session.dispatch(ViewerCommand::SetActiveTool(next));
        }
        let focus_lbl = if focus.active { "Exit Focus" } else { "Focus" };
        let focus_tip = if focus.active {
            "Exit Focus View and stream the full volume"
        } else {
            "Restrict high-resolution streaming to the Focus ROI"
        };
        ui.add_enabled_ui(focus.has_box || focus.active, |ui| {
            if segmented_button(ui, focus_lbl, focus.active, half_w, focus_tip).clicked() {
                session.dispatch(ViewerCommand::SetFocusRoiActive(!focus.active));
            }
        });
    });

    ui.add_space(4.0);
    let third_w = ((ui.available_width() - 8.0) / 3.0).max(48.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if segmented_button(
            ui,
            "From Clip",
            false,
            third_w,
            "Initialize Focus ROI from current clip bounds",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::CopyClipToFocusRoi);
        }
        if segmented_button(
            ui,
            "Wireframe",
            focus.show_box,
            third_w,
            "Toggle Focus ROI wireframe overlay",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::SetFocusRoiShowBox(!focus.show_box));
        }
        ui.add_enabled_ui(focus.has_box, |ui| {
            if segmented_button(ui, "Clear", false, third_w, "Clear Focus ROI box").clicked() {
                session.dispatch(ViewerCommand::ClearFocusRoi);
            }
        });
    });

    if !focus.has_box {
        return;
    }

    let est = session.estimate_focus_roi(atlas_slot_capacity);
    ui.add_space(4.0);
    let est_color = if est.fits_l0 {
        pal.text_secondary
    } else {
        pal.warn
    };
    ui.label(
        RichText::new(format!(
            "Target L{} · {} bricks ({})",
            est.target_lod,
            est.brick_count,
            format_bytes(est.estimated_bytes)
        ))
        .monospace()
        .size(11.5)
        .color(est_color),
    );

    let dims = session.manifest().dimensions_xyz;
    let mut bounds = focus.display_bounds();
    let mut changed = false;
    for (axis, lbl, lo_tip, hi_tip, slider_tip) in [
        (
            0usize,
            "X",
            "Minimum X voxel of Focus ROI",
            "Maximum X voxel of Focus ROI",
            "Adjust Focus ROI X range",
        ),
        (
            1,
            "Y",
            "Minimum Y voxel of Focus ROI",
            "Maximum Y voxel of Focus ROI",
            "Adjust Focus ROI Y range",
        ),
        (
            2,
            "Z",
            "Minimum Z voxel of Focus ROI",
            "Maximum Z voxel of Focus ROI",
            "Adjust Focus ROI Z range",
        ),
    ] {
        let max_v = dims[axis].max(1) as f32;
        let mut lo_v = (bounds.min_norm[axis] as f32) * max_v;
        let mut hi_v = (bounds.max_norm[axis] as f32) * max_v;
        ui.horizontal(|ui| {
            ui.label(RichText::new(lbl).color(pal.text_secondary));
            let mut lo_i = lo_v.round() as u32;
            let mut hi_i = hi_v.round() as u32;
            if tip_drag_value(ui, &mut lo_i, |dv| dv.range(0..=dims[axis]), lo_tip).changed() {
                lo_v = lo_i.min(hi_i.saturating_sub(1)) as f32;
                changed = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if tip_drag_value(ui, &mut hi_i, |dv| dv.range(0..=dims[axis]), hi_tip).changed() {
                    hi_v = hi_i.max(lo_i.saturating_add(1).min(dims[axis])) as f32;
                    changed = true;
                }
            });
        });
        if show_dual_range_slider(
            ui,
            match axis {
                0 => "focus-x",
                1 => "focus-y",
                _ => "focus-z",
            },
            &mut lo_v,
            &mut hi_v,
            0.0,
            max_v,
            slider_tip,
        )
        .is_some()
        {
            changed = true;
        }
        let min_span = min_axis_span_norm(dims[axis]);
        let lo_n = (f64::from(lo_v) / f64::from(max_v)).clamp(0.0, 1.0 - min_span);
        let hi_n = (f64::from(hi_v) / f64::from(max_v)).clamp(lo_n + min_span, 1.0);
        bounds.min_norm[axis] = lo_n;
        bounds.max_norm[axis] = hi_n;
    }
    let pointer_down = ui.input(|i| i.pointer.primary_down());
    if changed {
        if focus.active && pointer_down {
            session.dispatch(ViewerCommand::SetFocusRoiDraftBounds(bounds));
        } else {
            session.dispatch(ViewerCommand::SetFocusRoiBounds(bounds));
        }
    } else if !pointer_down && focus.active && focus.draft_bounds.is_some() {
        session.dispatch(ViewerCommand::CommitFocusRoiBounds);
    }
}
