use crate::config::AppConfig;
use crate::focus_ui::show_focus_section;
use crate::theme::{UiPalette, UiSurface, section_heading};
use crate::tooltips::{tip_combo_box, tip_drag_value, with_tooltip};
use crate::widgets::{
    DualRangeHandle, labeled_row_tip, segmented_button, selectable_item, show_dual_range_slider,
};
use egui::RichText;
use m4d_viewer::{AxisSnap, BackgroundPreset, ViewerCommand, ViewerSession};

pub fn show_render_tab(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    config: &mut AppConfig,
    surface: UiSurface,
    atlas_slot_capacity: usize,
) {
    let pal = UiPalette::from_visuals(ui.visuals());
    let vp = session.state().volume_params;
    let ortho = session.state().camera.orthographic;
    let show_scale_bar = session.state().show_scale_bar;

    section_heading(ui, "General");
    if surface == UiSurface::Desktop {
        let third_w = ((ui.available_width() - 8.0) / 3.0).max(52.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if segmented_button(
                ui,
                "Wireframe",
                vp.show_bounding_box,
                third_w,
                "Toggle 3D volume bounding wireframe",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetShowBoundingBox(!vp.show_bounding_box));
            }
            if segmented_button(
                ui,
                "Axes",
                vp.show_axes,
                third_w,
                "Toggle XYZ orientation axes",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetShowAxes(!vp.show_axes));
            }
            if segmented_button(
                ui,
                "Scale bar",
                show_scale_bar,
                third_w,
                "Toggle physical scale bar on 2D slices",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetShowScaleBar(!show_scale_bar));
            }
        });
        let proj_tip = "Choose perspective or orthographic 3D camera projection";
        labeled_row_tip(ui, "3D projection", proj_tip, |ui| {
            let cur = if ortho { "Orthographic" } else { "Perspective" };
            tip_combo_box(ui, "proj-3d", cur, Some(120.0), proj_tip, |ui| {
                if selectable_item(
                    ui,
                    !ortho,
                    "Perspective",
                    "Perspective projection with depth foreshortening",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetProjectionOrtho(false));
                }
                if selectable_item(
                    ui,
                    ortho,
                    "Orthographic",
                    "Parallel orthographic projection without depth foreshortening",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetProjectionOrtho(true));
                }
            });
        });
        let bg = session.state().background;
        let bg_tip = "Select background color for the 3D volume viewport";
        labeled_row_tip(ui, "3D background", bg_tip, |ui| {
            tip_combo_box(ui, "bg-preset", bg.label(), Some(120.0), bg_tip, |ui| {
                for preset in BackgroundPreset::ALL {
                    let preset_tip = format!("Use {} 3D background", preset.label());
                    if selectable_item(ui, bg == preset, preset.label(), &preset_tip).clicked() {
                        session.dispatch(ViewerCommand::SetBackground(preset));
                        config.default_background = preset;
                        config.save();
                    }
                }
            });
        });
        ui.add_space(2.0);
        let snap_w = ((ui.available_width() - 15.0) / 6.0).max(28.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            for (snap, lbl) in [
                (AxisSnap::PosX, "+X"),
                (AxisSnap::NegX, "-X"),
                (AxisSnap::PosY, "+Y"),
                (AxisSnap::NegY, "-Y"),
                (AxisSnap::PosZ, "+Z"),
                (AxisSnap::NegZ, "-Z"),
            ] {
                let snap_tip = format!("Snap 3D camera to look along {lbl}");
                if segmented_button(ui, lbl, false, snap_w, &snap_tip).clicked() {
                    session.dispatch(ViewerCommand::Snap3DAxis(snap));
                }
            }
        });
    } else {
        let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if segmented_button(
                ui,
                "Wireframe",
                vp.show_bounding_box,
                half_w,
                "Toggle 3D volume bounding wireframe",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetShowBoundingBox(!vp.show_bounding_box));
            }
            if segmented_button(
                ui,
                "Axes",
                vp.show_axes,
                half_w,
                "Toggle XYZ orientation axes",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetShowAxes(!vp.show_axes));
            }
        });
    }

    ui.add_space(6.0);
    ui.separator();
    section_heading(ui, "Clipping");

    let dims = session.manifest().dimensions_xyz;
    let pkg_id = session.manifest().package_identifier;
    let mut clip = vp.clip;
    let mut clip_changed = false;
    ui.push_id(pkg_id, |ui| {
        for (axis, lbl) in [(0usize, "X"), (1, "Y"), (2, "Z")] {
            let dim = dims[axis];
            let min_vox = dim.min(1);
            let max_v = dim.max(1) as f32;
            let mut lo_i = ((clip.min_norm[axis] * f64::from(dim.max(1))).round() as u32)
                .min(dim.saturating_sub(min_vox));
            let mut hi_i = ((clip.max_norm[axis] * f64::from(dim.max(1))).round() as u32)
                .clamp((lo_i + min_vox).min(dim), dim);
            let mut axis_changed = false;
            let lo_tip = format!("Lower {lbl} clipping bound in voxels");
            let hi_tip = format!("Upper {lbl} clipping bound in voxels");
            let slider_tip = format!("Drag handles to adjust {lbl} clipping range");
            ui.horizontal(|ui| {
                with_tooltip(
                    ui.label(RichText::new(lbl).color(pal.text_secondary)),
                    &slider_tip,
                );
                let lo_ch = tip_drag_value(
                    ui,
                    &mut lo_i,
                    |dv| dv.range(0..=dim).update_while_editing(false),
                    &lo_tip,
                )
                .changed();
                let mut hi_ch = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    hi_ch = tip_drag_value(
                        ui,
                        &mut hi_i,
                        |dv| dv.range(0..=dim).update_while_editing(false),
                        &hi_tip,
                    )
                    .changed();
                });
                if lo_ch {
                    lo_i = lo_i.min(dim.saturating_sub(min_vox));
                    hi_i = hi_i.max((lo_i + min_vox).min(dim));
                    axis_changed = true;
                } else if hi_ch {
                    hi_i = hi_i.max(min_vox);
                    lo_i = lo_i.min(hi_i.saturating_sub(min_vox));
                    axis_changed = true;
                }
            });
            let mut lo_v = lo_i as f32;
            let mut hi_v = hi_i as f32;
            match show_dual_range_slider(
                ui,
                match axis {
                    0 => "clip-x",
                    1 => "clip-y",
                    _ => "clip-z",
                },
                &mut lo_v,
                &mut hi_v,
                0.0,
                max_v,
                &slider_tip,
            ) {
                Some(DualRangeHandle::Low) => {
                    lo_i = (lo_v.round() as u32).min(hi_i.saturating_sub(min_vox));
                    axis_changed = true;
                }
                Some(DualRangeHandle::High) => {
                    hi_i = (hi_v.round() as u32).max((lo_i + min_vox).min(dim));
                    axis_changed = true;
                }
                None => {}
            }
            if axis_changed {
                let denom = f64::from(dim.max(1));
                clip.min_norm[axis] = (f64::from(lo_i) / denom).clamp(0.0, 1.0);
                clip.max_norm[axis] = (f64::from(hi_i) / denom).clamp(clip.min_norm[axis], 1.0);
                clip_changed = true;
            }
        }
    });
    if clip_changed {
        session.dispatch(ViewerCommand::SetClipBounds(clip));
    }

    let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        if segmented_button(
            ui,
            "Wireframe",
            vp.show_clipping_box,
            half_w,
            "Toggle clipping box wireframe overlay",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::SetShowClippingBox(!vp.show_clipping_box));
        }
        if segmented_button(
            ui,
            "Reset",
            false,
            half_w,
            "Reset clipping bounds to full volume",
        )
        .clicked()
        {
            session.dispatch(ViewerCommand::ResetClipBounds);
        }
    });

    if surface == UiSurface::Desktop {
        ui.add_space(6.0);
        ui.separator();
        show_focus_section(ui, session, atlas_slot_capacity);
    } else {
        let focus = session.state().focus_roi;
        if focus.has_box || focus.active {
            ui.add_space(6.0);
            ui.separator();
            section_heading(ui, "Focus View");
            let third_w = ((ui.available_width() - 8.0) / 3.0).max(52.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (focus_lbl, focus_tip) = if focus.active {
                    ("Exit Focus", "Exit Focus View and restore full volume")
                } else {
                    (
                        "Focus",
                        "Restrict 3D view to the focus box at higher detail",
                    )
                };
                if segmented_button(ui, focus_lbl, focus.active, third_w, focus_tip).clicked() {
                    session.dispatch(ViewerCommand::SetFocusRoiActive(!focus.active));
                }
                if segmented_button(
                    ui,
                    "Wireframe",
                    focus.show_box,
                    third_w,
                    "Toggle focus box wireframe overlay",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetFocusRoiShowBox(!focus.show_box));
                }
                ui.add_enabled_ui(focus.has_box, |ui| {
                    if segmented_button(ui, "Clear", false, third_w, "Clear focus box region")
                        .clicked()
                    {
                        session.dispatch(ViewerCommand::ClearFocusRoi);
                    }
                });
            });
        }
    }
}
