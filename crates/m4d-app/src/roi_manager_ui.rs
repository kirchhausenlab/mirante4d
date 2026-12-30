use crate::icons::{Icon, icon_button};
use crate::theme::UiPalette;
use crate::tooltips::{
    allocate_hover_exact_size, tip_button, tip_button_enabled, tip_checkbox, tip_drag_value,
};
use crate::widgets::selectable_item;
use egui::{Color32, RichText, Vec2};
use glam::{DQuat, EulerRot};
use m4d_annotations::{RoiShape, canonical_quat, effective_spacing_along, is_local_axis_singleton};
use m4d_viewer::{LayoutMode, ViewerSession};

#[derive(Clone, Copy)]
struct EulerCache {
    linked_id: Option<u32>,
    quat: [f64; 4],
    deg: [f64; 3],
}

pub enum RoiManagerAction {
    ConfirmClearAll,
    MeasureActive,
    MultiMeasure,
    OpenPlotProfile,
    Error(String),
}

pub fn show_roi_manager_window(
    ctx: &egui::Context,
    open: &mut bool,
    session: &mut ViewerSession,
    enabled: bool,
) -> Option<RoiManagerAction> {
    if !*open {
        return None;
    }
    let mut action = None;
    let mut is_open = *open;

    let r = ctx.content_rect();
    egui::Window::new("ROI Manager")
        .open(&mut is_open)
        .order(egui::Order::Middle)
        .enabled(enabled)
        .collapsible(false)
        .resizable(true)
        .default_pos(egui::Pos2::new(
            (r.right() - 306.0).max(280.0),
            r.top() + 84.0,
        ))
        .default_size(Vec2::new(290.0, 420.0))
        .show(ctx, |ui| {
            let pal = UiPalette::from_visuals(ui.visuals());
            let records = session.annotations().roi_records();
            let active_opt = session.annotations().active_roi().cloned();
            let linked_id = active_opt.as_ref().and_then(|a| a.linked_saved_id);
            let active_locked = session.annotations().is_active_roi_locked();
            let measure_busy = session.annotations().is_measure_running();

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                if tip_button_enabled(
                    ui,
                    active_opt.is_some(),
                    "Add",
                    "Save the active ROI to ROI Manager (T)",
                )
                .clicked()
                    && let Err(e) = session.annotations_mut().add_active_roi_to_manager()
                {
                    action = Some(RoiManagerAction::Error(e.to_string()));
                }
                if tip_button_enabled(
                    ui,
                    linked_id.is_some() && !active_locked,
                    "Update",
                    "Update the selected saved ROI with current geometry",
                )
                .clicked()
                    && let Err(e) = session.annotations_mut().update_linked_roi_from_active()
                {
                    action = Some(RoiManagerAction::Error(e.to_string()));
                }
                if tip_button_enabled(
                    ui,
                    linked_id.is_some() && !active_locked,
                    "Delete",
                    "Delete the selected saved ROI",
                )
                .clicked()
                    && let Some(id) = linked_id
                    && let Some(store) = session.annotations_mut().rois_mut()
                {
                    if let Err(e) = store.delete_roi(id) {
                        action = Some(RoiManagerAction::Error(e.to_string()));
                    } else {
                        session.mark_all_dirty();
                    }
                }
                if tip_button_enabled(
                    ui,
                    linked_id.is_some(),
                    "Duplicate",
                    "Duplicate the selected saved ROI",
                )
                .clicked()
                    && let Some(id) = linked_id
                    && let Some(store) = session.annotations_mut().rois_mut()
                    && let Err(e) = store.duplicate_roi(id)
                {
                    action = Some(RoiManagerAction::Error(e.to_string()));
                }
                if tip_button_enabled(
                    ui,
                    !records.is_empty(),
                    "Clear all",
                    "Remove all saved ROIs after confirmation",
                )
                .clicked()
                {
                    action = Some(RoiManagerAction::ConfirmClearAll);
                }
            });

            ui.horizontal(|ui| {
                if tip_button_enabled(
                    ui,
                    !measure_busy && active_opt.is_some(),
                    "Measure",
                    "Measure the active ROI (M)",
                )
                .clicked()
                {
                    action = Some(RoiManagerAction::MeasureActive);
                }
                if tip_button_enabled(
                    ui,
                    !measure_busy && !records.is_empty(),
                    "Multi-Measure",
                    "Measure all saved ROIs",
                )
                .clicked()
                {
                    action = Some(RoiManagerAction::MultiMeasure);
                }
                if tip_button_enabled(
                    ui,
                    matches!(
                        active_opt.as_ref().map(|a| a.shape),
                        Some(RoiShape::Line { .. })
                    ),
                    "Profile",
                    "Plot intensity profile along active Line ROI (K)",
                )
                .clicked()
                {
                    action = Some(RoiManagerAction::OpenPlotProfile);
                }
            });

            ui.horizontal(|ui| {
                let mut show_all = session.annotations().show_all_rois;
                if tip_checkbox(
                    ui,
                    &mut show_all,
                    "Show All",
                    "Display all visible saved ROIs simultaneously",
                )
                .changed()
                {
                    session.annotations_mut().show_all_rois = show_all;
                    session.mark_all_dirty();
                }
                let mut show_lbl = session.annotations().show_roi_labels;
                if tip_checkbox(
                    ui,
                    &mut show_lbl,
                    "Labels",
                    "Show ROI name labels in viewports",
                )
                .changed()
                {
                    session.annotations_mut().show_roi_labels = show_lbl;
                    session.mark_all_dirty();
                }
            });

            ui.separator();

            egui::ScrollArea::vertical()
                .max_height(175.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for rec in &records {
                        let is_sel = linked_id == Some(rec.id);
                        ui.horizontal(|ui| {
                            let (sr, _) = allocate_hover_exact_size(ui, Vec2::splat(10.0));
                            ui.painter().rect_filled(
                                sr,
                                2.0,
                                Color32::from_rgb(
                                    rec.color_rgb[0],
                                    rec.color_rgb[1],
                                    rec.color_rgb[2],
                                ),
                            );
                            let lbl_resp = selectable_item(
                                ui,
                                is_sel,
                                &rec.name,
                                "Select saved ROI (double-click to center view)",
                            );
                            if lbl_resp.double_clicked() {
                                session.select_saved_roi(rec.id, true);
                            } else if lbl_resp.clicked() {
                                session.select_saved_roi(rec.id, false);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let lock_icon = if rec.locked {
                                        Icon::Lock
                                    } else {
                                        Icon::LockOpen
                                    };
                                    if icon_button(
                                        ui, lock_icon, 18.0, rec.locked, true, "Lock ROI",
                                    )
                                    .clicked()
                                        && let Some(store) = session.annotations_mut().rois_mut()
                                        && let Err(e) = store.update_roi_metadata(
                                            rec.id,
                                            rec.name.clone(),
                                            rec.color_rgb,
                                            rec.visible,
                                            !rec.locked,
                                            rec.timepoint,
                                        )
                                    {
                                        action = Some(RoiManagerAction::Error(e.to_string()));
                                    }
                                    let eye = if rec.visible { Icon::Eye } else { Icon::EyeOff };
                                    if icon_button(
                                        ui,
                                        eye,
                                        18.0,
                                        rec.visible,
                                        true,
                                        "Toggle visibility",
                                    )
                                    .clicked()
                                        && let Some(store) = session.annotations_mut().rois_mut()
                                    {
                                        if let Err(e) = store.update_roi_metadata(
                                            rec.id,
                                            rec.name.clone(),
                                            rec.color_rgb,
                                            !rec.visible,
                                            rec.locked,
                                            rec.timepoint,
                                        ) {
                                            action = Some(RoiManagerAction::Error(e.to_string()));
                                        } else {
                                            session.mark_all_dirty();
                                        }
                                    }
                                },
                            );
                        });
                    }
                });

            if let Some(mut active) = active_opt {
                ui.separator();
                let dims = session.manifest().dimensions_xyz;
                let sp = session.manifest().effective_spacing_micrometers();
                let ext = [
                    f64::from(dims[0]) * sp[0],
                    f64::from(dims[1]) * sp[1],
                    f64::from(dims[2]) * sp[2],
                ];
                let (mn, mx) = active.shape.aabb();
                ui.label(
                    RichText::new(format!(
                        "{}  [{:.1},{:.1},{:.1}]–[{:.1},{:.1},{:.1}]",
                        active.shape.kind_name(),
                        mn[0],
                        mn[1],
                        mn[2],
                        mx[0],
                        mx[1],
                        mx[2]
                    ))
                    .monospace()
                    .size(10.5)
                    .color(pal.text_secondary),
                );
                let mut changed = false;
                let shape_axes = active.shape.local_axes();
                let is_identity_rot = active.shape.is_identity_rotation();
                ui.add_enabled_ui(!active_locked, |ui| match &mut active.shape {
                    RoiShape::Line {
                        p0,
                        p1,
                        thickness_voxels,
                    } => {
                        ui.horizontal(|ui| {
                            ui.label("Thickness");
                            changed |= tip_drag_value(
                                ui,
                                thickness_voxels,
                                |dv| dv.range(1..=256).suffix(" vox"),
                                "Line ROI sampling thickness in voxels",
                            )
                            .changed();
                        });
                        for (lbl, pt) in [("P0", p0), ("P1", p1)] {
                            ui.horizontal(|ui| {
                                ui.label(lbl);
                                for (a, ax_tip) in [
                                    (0, "Line endpoint X coordinate"),
                                    (1, "Line endpoint Y coordinate"),
                                    (2, "Line endpoint Z coordinate"),
                                ] {
                                    changed |= tip_drag_value(
                                        ui,
                                        &mut pt[a],
                                        |dv| dv.range(0.0..=ext[a]).speed(sp[a] * 0.5),
                                        ax_tip,
                                    )
                                    .changed();
                                }
                            });
                        }
                    }
                    RoiShape::Box {
                        center,
                        half_extents,
                        rotation,
                    }
                    | RoiShape::Ellipsoid {
                        center,
                        half_extents,
                        rotation,
                    } => {
                        let axes = shape_axes;
                        let ext_diag = (ext[0] * ext[0] + ext[1] * ext[1] + ext[2] * ext[2]).sqrt();
                        ui.horizontal(|ui| {
                            ui.label("Center");
                            for (a, ax_tip) in [
                                (0, "ROI center X coordinate"),
                                (1, "ROI center Y coordinate"),
                                (2, "ROI center Z coordinate"),
                            ] {
                                let singleton = dims[a] <= 1;
                                if singleton {
                                    center[a] = 0.5 * sp[a];
                                }
                                ui.add_enabled_ui(!singleton, |ui| {
                                    changed |= tip_drag_value(
                                        ui,
                                        &mut center[a],
                                        |dv| dv.range(0.0..=ext[a]).speed(sp[a] * 0.5),
                                        ax_tip,
                                    )
                                    .changed();
                                });
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Size");
                            for (a, ax_tip) in [
                                (0, "ROI extent along local X axis"),
                                (1, "ROI extent along local Y axis"),
                                (2, "ROI extent along local Z axis"),
                            ] {
                                let singleton = is_local_axis_singleton(&axes, a, dims);
                                let other_flat = (0..3)
                                    .filter(|&i| i != a)
                                    .any(|i| half_extents[i].abs() <= 1e-12);
                                let min_size = if other_flat {
                                    effective_spacing_along(axes[a], sp)
                                } else {
                                    0.0
                                };
                                let mut size = 2.0 * half_extents[a];
                                ui.add_enabled_ui(!singleton, |ui| {
                                    let resp = tip_drag_value(
                                        ui,
                                        &mut size,
                                        |dv| {
                                            dv.range(min_size..=(2.0 * ext_diag)).speed(sp[a] * 0.5)
                                        },
                                        ax_tip,
                                    );
                                    if resp.changed() {
                                        half_extents[a] = (0.5 * size).max(0.0);
                                        changed = true;
                                    }
                                });
                            }
                        });
                        let singletons: Vec<usize> = (0..3).filter(|&a| dims[a] <= 1).collect();
                        let cache_id = ui.make_persistent_id("roi_mgr_euler");
                        let canon_q = canonical_quat(*rotation);
                        let cached = ui.ctx().data(|d| d.get_temp::<EulerCache>(cache_id));
                        let mut deg = match cached {
                            Some(c)
                                if c.linked_id == linked_id
                                    && (0..4).all(|i| (c.quat[i] - canon_q[i]).abs() <= 1e-9) =>
                            {
                                c.deg
                            }
                            _ => {
                                let (rx, ry, rz) =
                                    DQuat::from_array(canon_q).to_euler(EulerRot::XYZ);
                                [rx, ry, rz].map(|v| {
                                    let d = v.to_degrees();
                                    if d.abs() <= 1e-9 { 0.0 } else { d }
                                })
                            }
                        };
                        let mut rot_changed = false;
                        ui.horizontal(|ui| {
                            ui.label("Rot");
                            let rot_tips = [
                                "ROI rotation around X axis (degrees)",
                                "ROI rotation around Y axis (degrees)",
                                "ROI rotation around Z axis (degrees)",
                            ];
                            for (a, val) in deg.iter_mut().enumerate() {
                                let locked_axis = singletons.len() >= 2
                                    || (singletons.len() == 1 && a != singletons[0]);
                                if locked_axis {
                                    *val = 0.0;
                                }
                                ui.add_enabled_ui(!locked_axis, |ui| {
                                    rot_changed |= tip_drag_value(
                                        ui,
                                        val,
                                        |dv| dv.range(-180.0..=180.0).speed(1.0).suffix("°"),
                                        rot_tips[a],
                                    )
                                    .changed();
                                });
                            }
                            if !is_identity_rot
                                && tip_button(ui, "0°", "Reset ROI rotation to 0 degrees").clicked()
                            {
                                deg = [0.0; 3];
                                rot_changed = true;
                            }
                        });
                        if rot_changed {
                            let dq = DQuat::from_euler(
                                EulerRot::XYZ,
                                deg[0].to_radians(),
                                deg[1].to_radians(),
                                deg[2].to_radians(),
                            );
                            let new_q = canonical_quat(dq.to_array());
                            *rotation = new_q;
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(
                                    cache_id,
                                    EulerCache {
                                        linked_id,
                                        quat: new_q,
                                        deg,
                                    },
                                );
                            });
                            changed = true;
                        } else {
                            ui.ctx().data_mut(|d| {
                                d.insert_temp(
                                    cache_id,
                                    EulerCache {
                                        linked_id,
                                        quat: canon_q,
                                        deg,
                                    },
                                );
                            });
                        }
                    }
                });
                if changed {
                    let before = session.annotations().active_roi().cloned();
                    active.shape = active.shape.normalized();
                    session
                        .annotations_mut()
                        .commit_active_roi_edit(before, Some(active.clone()));
                    session.mark_all_dirty();
                }

                if session.state().timepoint_count > 1 {
                    let cur_t = session.displayed_timepoint();
                    ui.horizontal(|ui| {
                        let all_t = active.timepoint.is_none();
                        if selectable_item(
                            ui,
                            all_t,
                            "All T",
                            "Apply this ROI across all timepoints",
                        )
                        .clicked()
                            && !all_t
                        {
                            let before = session.annotations().active_roi().cloned();
                            active.timepoint = None;
                            session
                                .annotations_mut()
                                .commit_active_roi_edit(before, Some(active.clone()));
                            session.mark_all_dirty();
                        }
                        if selectable_item(
                            ui,
                            !all_t,
                            "Current T",
                            "Bind this ROI to the current timepoint only",
                        )
                        .clicked()
                            && all_t
                        {
                            let before = session.annotations().active_roi().cloned();
                            active.timepoint = Some(cur_t);
                            session
                                .annotations_mut()
                                .commit_active_roi_edit(before, Some(active.clone()));
                            session.mark_all_dirty();
                        }
                    });
                }

                ui.horizontal_wrapped(|ui| {
                    if let Some(id) = linked_id
                        && tip_button(ui, "Center", "Center slices and camera on this ROI")
                            .clicked()
                    {
                        session.select_saved_roi(id, true);
                    }
                    if !active.shape.is_identity_rotation()
                        && !matches!(active.shape, RoiShape::Line { .. })
                        && tip_button_enabled(
                            ui,
                            session.state().layout != LayoutMode::Volume3D,
                            "Align slice",
                            "Align oblique 2D slice orientation to this rotated ROI",
                        )
                        .clicked()
                    {
                        session.align_slice_to_active_roi();
                    }
                    if tip_button(
                        ui,
                        "Send to Focus View",
                        "Use this ROI bounding box as the Focus View region",
                    )
                    .clicked()
                    {
                        session.send_active_roi_to_focus();
                    }
                });
            }
        });

    *open = is_open;
    action
}
