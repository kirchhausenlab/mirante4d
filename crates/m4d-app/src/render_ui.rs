use crate::config::AppConfig;
use crate::focus_ui::show_focus_section;
use crate::theme::{UiPalette, UiSurface, section_heading};
use crate::widgets::{
    DualRangeHandle, labeled_row, labeled_slider_f32, labeled_slider_u32, segmented_button,
    selectable_item, show_dual_range_slider, show_iso_light_sphere,
};
use egui::RichText;
use m4d_format::PhysicalUnit;
use m4d_render::{Filtering, JitterMode};
use m4d_viewer::{AxisSnap, BackgroundPreset, PlaybackPreference, ViewerCommand, ViewerSession};
use std::time::Instant;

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
    let show_crosshairs = session.state().show_crosshairs;

    section_heading(ui, "General");
    if surface == UiSurface::Desktop {
        let third_w = ((ui.available_width() - 8.0) / 3.0).max(52.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if segmented_button(ui, "Wireframe", vp.show_bounding_box, third_w).clicked() {
                session.dispatch(ViewerCommand::SetShowBoundingBox(!vp.show_bounding_box));
            }
            if segmented_button(ui, "Axes", vp.show_axes, third_w)
                .on_hover_text("Orientation axes")
                .clicked()
            {
                session.dispatch(ViewerCommand::SetShowAxes(!vp.show_axes));
            }
            if segmented_button(ui, "Scale bar", show_scale_bar, third_w).clicked() {
                session.dispatch(ViewerCommand::SetShowScaleBar(!show_scale_bar));
            }
        });
        let mut crosshairs = show_crosshairs;
        if ui.checkbox(&mut crosshairs, "Slice crosshairs").changed() {
            session.dispatch(ViewerCommand::SetShowCrosshairs(crosshairs));
            config.show_crosshairs = crosshairs;
            config.save();
        }
        labeled_row(ui, "3D projection", |ui| {
            let cur = if ortho { "Orthographic" } else { "Perspective" };
            egui::ComboBox::from_id_salt("proj-3d")
                .width(120.0)
                .selected_text(cur)
                .show_ui(ui, |ui| {
                    if selectable_item(ui, !ortho, "Perspective").clicked() {
                        session.dispatch(ViewerCommand::SetProjectionOrtho(false));
                    }
                    if selectable_item(ui, ortho, "Orthographic").clicked() {
                        session.dispatch(ViewerCommand::SetProjectionOrtho(true));
                    }
                });
        });
        let bg = session.state().background;
        labeled_row(ui, "3D background", |ui| {
            egui::ComboBox::from_id_salt("bg-preset")
                .width(120.0)
                .selected_text(bg.label())
                .show_ui(ui, |ui| {
                    for preset in BackgroundPreset::ALL {
                        if selectable_item(ui, bg == preset, preset.label()).clicked() {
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
                if segmented_button(ui, lbl, false, snap_w).clicked() {
                    session.dispatch(ViewerCommand::Snap3DAxis(snap));
                }
            }
        });
    } else {
        let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if segmented_button(ui, "Wireframe", vp.show_bounding_box, half_w).clicked() {
                session.dispatch(ViewerCommand::SetShowBoundingBox(!vp.show_bounding_box));
            }
            if segmented_button(ui, "Axes", vp.show_axes, half_w).clicked() {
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
            ui.horizontal(|ui| {
                ui.label(RichText::new(lbl).color(pal.text_secondary));
                let lo_ch = ui
                    .add(
                        egui::DragValue::new(&mut lo_i)
                            .range(0..=dim)
                            .update_while_editing(false),
                    )
                    .changed();
                let mut hi_ch = false;
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    hi_ch = ui
                        .add(
                            egui::DragValue::new(&mut hi_i)
                                .range(0..=dim)
                                .update_while_editing(false),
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
        if segmented_button(ui, "Wireframe", vp.show_clipping_box, half_w).clicked() {
            session.dispatch(ViewerCommand::SetShowClippingBox(!vp.show_clipping_box));
        }
        if segmented_button(ui, "Reset", false, half_w).clicked() {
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
                let focus_lbl = if focus.active { "Exit Focus" } else { "Focus" };
                if segmented_button(ui, focus_lbl, focus.active, third_w).clicked() {
                    session.dispatch(ViewerCommand::SetFocusRoiActive(!focus.active));
                }
                if segmented_button(ui, "Wireframe", focus.show_box, third_w).clicked() {
                    session.dispatch(ViewerCommand::SetFocusRoiShowBox(!focus.show_box));
                }
                ui.add_enabled_ui(focus.has_box, |ui| {
                    if segmented_button(ui, "Clear", false, third_w).clicked() {
                        session.dispatch(ViewerCommand::ClearFocusRoi);
                    }
                });
            });
        }
    }
}

pub fn show_settings_tab(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    config: &mut AppConfig,
    now: Instant,
    surface: UiSurface,
) {
    let vp = session.state().volume_params;
    let slice_filt = session.state().slice_filtering;
    let res_scale = session.state().resolution_scale;

    section_heading(ui, "General");
    if session.manifest().voxel_spacing_micrometers.is_some() {
        let cur_unit = session
            .state()
            .effective_physical_unit(session.manifest())
            .unwrap_or(PhysicalUnit::Micrometer);
        labeled_row(ui, "Physical unit", |ui| {
            egui::ComboBox::from_id_salt("phys-unit")
                .width(120.0)
                .selected_text(cur_unit.symbol())
                .show_ui(ui, |ui| {
                    for u in [
                        PhysicalUnit::Angstrom,
                        PhysicalUnit::Nanometer,
                        PhysicalUnit::Micrometer,
                        PhysicalUnit::Millimeter,
                    ] {
                        if selectable_item(ui, cur_unit == u, u.symbol()).clicked() {
                            session.dispatch(ViewerCommand::SetPhysicalUnit(Some(u)));
                        }
                    }
                });
        });
    }

    if surface == UiSurface::Desktop {
        let mut speed = session.state().movement_speed;
        if labeled_slider_f32(
            ui,
            "Movement speed",
            &mut speed,
            0.1..=10.0,
            |v| format!("{v:.2}×"),
            true,
        ) {
            session.dispatch(ViewerCommand::SetMovementSpeed(speed));
        }

        let mut hover_on = session.state().show_hover_aid;
        if ui.checkbox(&mut hover_on, "Hover marker").changed() {
            session.dispatch(ViewerCommand::SetShowHoverAid(hover_on));
            config.show_hover_aid = hover_on;
            config.save();
        }
        let mut hover_r = session.state().hover_radius_voxels;
        if labeled_slider_f32(
            ui,
            "Hover radius",
            &mut hover_r,
            1.0..=10.0,
            |v| format!("{v:.1} vox"),
            false,
        ) {
            session.dispatch(ViewerCommand::SetHoverRadius(hover_r));
        }
    }

    ui.add_space(6.0);
    ui.separator();
    section_heading(ui, "Performance");

    labeled_row(ui, "Slice filtering", |ui| {
        let cur = if slice_filt == Filtering::Nearest {
            "Nearest"
        } else {
            "Trilinear"
        };
        egui::ComboBox::from_id_salt("slice-filt")
            .width(120.0)
            .selected_text(cur)
            .show_ui(ui, |ui| {
                if selectable_item(ui, slice_filt == Filtering::Nearest, "Nearest").clicked() {
                    session.dispatch(ViewerCommand::SetSliceFiltering(Filtering::Nearest));
                }
                if selectable_item(ui, slice_filt == Filtering::Trilinear, "Trilinear").clicked() {
                    session.dispatch(ViewerCommand::SetSliceFiltering(Filtering::Trilinear));
                }
            });
    });

    labeled_row(ui, "3D filtering", |ui| {
        let cur = if vp.filtering == Filtering::Nearest {
            "Nearest"
        } else {
            "Trilinear"
        };
        egui::ComboBox::from_id_salt("vol-filt")
            .width(120.0)
            .selected_text(cur)
            .show_ui(ui, |ui| {
                if selectable_item(ui, vp.filtering == Filtering::Nearest, "Nearest").clicked() {
                    session.dispatch(ViewerCommand::SetFiltering(Filtering::Nearest));
                    config.default_filtering = Filtering::Nearest;
                    config.save();
                }
                if selectable_item(ui, vp.filtering == Filtering::Trilinear, "Trilinear").clicked()
                {
                    session.dispatch(ViewerCommand::SetFiltering(Filtering::Trilinear));
                    config.default_filtering = Filtering::Trilinear;
                    config.save();
                }
            });
    });

    if surface == UiSurface::Desktop {
        labeled_row(ui, "3D resolution scale", |ui| {
            let cur_lbl = if (res_scale - 0.25).abs() < 0.05 {
                "25%"
            } else if (res_scale - 0.50).abs() < 0.05 {
                "50%"
            } else if (res_scale - 0.75).abs() < 0.05 {
                "75%"
            } else {
                "100%"
            };
            egui::ComboBox::from_id_salt("res-scale")
                .width(120.0)
                .selected_text(cur_lbl)
                .show_ui(ui, |ui| {
                    for (val, lbl) in [
                        (0.25f32, "25%"),
                        (0.50, "50%"),
                        (0.75, "75%"),
                        (1.0, "100%"),
                    ] {
                        if selectable_item(ui, (res_scale - val).abs() < 0.05, lbl).clicked() {
                            session.dispatch(ViewerCommand::SetResolutionScale(val));
                        }
                    }
                });
        });

        let mut motion_scale = session.state().interactive_res_scale;
        if ui
            .checkbox(&mut motion_scale, "75% scale while moving 3D")
            .changed()
        {
            session.dispatch(ViewerCommand::SetInteractiveResScale(motion_scale));
            config.interactive_motion_scale = motion_scale;
            config.save();
        }
    }

    let mut spv = vp.samples_per_voxel;
    if labeled_slider_f32(
        ui,
        "3D ray samples/voxel",
        &mut spv,
        0.125..=2.0,
        |v| format!("{v:.2}"),
        true,
    ) {
        session.dispatch(ViewerCommand::SetSamplingRate(spv));
    }

    labeled_row(ui, "Jitter", |ui| {
        let cur = match vp.jitter_mode {
            JitterMode::Off => "Off",
            JitterMode::RayOffset => "Ray offset",
            JitterMode::PerSample => "Per sample",
        };
        egui::ComboBox::from_id_salt("jitter-mode")
            .width(120.0)
            .selected_text(cur)
            .show_ui(ui, |ui| {
                for (mode, lbl) in [
                    (JitterMode::Off, "Off"),
                    (JitterMode::RayOffset, "Ray offset"),
                    (JitterMode::PerSample, "Per sample"),
                ] {
                    if selectable_item(ui, vp.jitter_mode == mode, lbl).clicked() {
                        session.dispatch(ViewerCommand::SetJitter {
                            mode,
                            strength: vp.jitter_strength,
                        });
                    }
                }
            });
    });
    if vp.jitter_mode != JitterMode::Off {
        let mut js = vp.jitter_strength * 100.0;
        if labeled_slider_f32(
            ui,
            "Jitter strength",
            &mut js,
            0.0..=100.0,
            |v| format!("{v:.0}%"),
            false,
        ) {
            session.dispatch(ViewerCommand::SetJitter {
                mode: vp.jitter_mode,
                strength: js / 100.0,
            });
        }
    }

    if session.state().timepoint_count > 1 {
        ui.add_space(6.0);
        ui.separator();
        section_heading(ui, "Playback");
        let cur_t = session.state().timepoint;
        let mut fps = (session.playback().fps().round() as u32).clamp(1, 120);
        if labeled_slider_u32(ui, "FPS cap", &mut fps, 1..=120, |v| format!("{v}")) {
            session.playback_mut().set_fps(f64::from(fps), cur_t, now);
        }
        let mut cache_ahead = session.playback().cache_ahead();
        if labeled_slider_u32(ui, "Cache ahead", &mut cache_ahead, 1..=10, |v| {
            format!("{v}")
        }) {
            session.playback_mut().set_cache_ahead(cache_ahead);
        }
        let pref = session.playback().preference();
        let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if segmented_button(ui, "Cadence", pref == PlaybackPreference::Cadence, half_w)
                .clicked()
            {
                session
                    .playback_mut()
                    .set_preference(PlaybackPreference::Cadence);
            }
            if segmented_button(ui, "Quality", pref == PlaybackPreference::Quality, half_w)
                .clicked()
            {
                session
                    .playback_mut()
                    .set_preference(PlaybackPreference::Quality);
            }
        });
    }

    ui.add_space(6.0);
    ui.separator();
    section_heading(ui, "ISO lighting");
    let mut lighting = vp.lighting;
    let mut light_ch = false;
    light_ch |= labeled_slider_f32(
        ui,
        "Ambient",
        &mut lighting.ambient,
        0.0..=1.0,
        |v| format!("{v:.2}"),
        false,
    );
    light_ch |= labeled_slider_f32(
        ui,
        "Diffuse",
        &mut lighting.diffuse,
        0.0..=1.0,
        |v| format!("{v:.2}"),
        false,
    );
    light_ch |= labeled_slider_f32(
        ui,
        "Specular",
        &mut lighting.specular,
        0.0..=1.0,
        |v| format!("{v:.2}"),
        false,
    );
    light_ch |= ui
        .checkbox(&mut lighting.tied_to_camera, "Tie to camera")
        .changed();
    if show_iso_light_sphere(ui, &mut lighting.direction_view, lighting.tied_to_camera) {
        light_ch = true;
    }
    if light_ch {
        session.dispatch(ViewerCommand::SetLighting(lighting));
    }
}
