use crate::config::AppConfig;
use crate::theme::{UiPalette, UiSurface, section_heading};
use crate::tooltips::{tip_button, tip_checkbox, tip_combo_box, tip_drag_value, with_tooltip};
use crate::widgets::{
    labeled_row_tip, labeled_slider_f32, labeled_slider_u32, segmented_button, selectable_item,
    show_iso_light_sphere,
};
use egui::RichText;
use m4d_format::{GlassReference, PhysicalUnit, ReferenceAxis};
use m4d_render::{Filtering, JitterMode};
use m4d_viewer::{PlaybackPreference, ViewerCommand, ViewerSession};
use std::time::Instant;

pub fn show_settings_tab(
    ui: &mut egui::Ui,
    session: &mut ViewerSession,
    config: &mut AppConfig,
    now: Instant,
    surface: UiSurface,
) {
    let pal = UiPalette::from_visuals(ui.visuals());
    let vp = session.state().volume_params;
    let slice_filt = session.state().slice_filtering;
    let res_scale = session.state().resolution_scale;

    section_heading(ui, "General");
    if session.manifest().voxel_spacing_micrometers.is_some() {
        let cur_unit = session
            .state()
            .effective_physical_unit(session.manifest())
            .unwrap_or(PhysicalUnit::Micrometer);
        let unit_tip = "Physical display unit for mouse coordinates, dataset details, measurements, plots, and brush size";
        labeled_row_tip(ui, "Physical unit", unit_tip, |ui| {
            tip_combo_box(
                ui,
                "phys-unit",
                cur_unit.symbol(),
                Some(120.0),
                unit_tip,
                |ui| {
                    for u in [
                        PhysicalUnit::Angstrom,
                        PhysicalUnit::Nanometer,
                        PhysicalUnit::Micrometer,
                        PhysicalUnit::Millimeter,
                    ] {
                        let u_tip = format!(
                            "Display physical coordinates and measurements in {}",
                            u.symbol()
                        );
                        if selectable_item(ui, cur_unit == u, u.symbol(), &u_tip).clicked() {
                            session.dispatch(ViewerCommand::SetPhysicalUnit(Some(u)));
                        }
                    }
                },
            );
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
            "Scale keyboard camera movement and pan speed",
        ) {
            session.dispatch(ViewerCommand::SetMovementSpeed(speed));
        }

        let mut hover_on = session.state().show_hover_aid;
        if tip_checkbox(
            ui,
            &mut hover_on,
            "Show hover marker",
            "Show 3D cursor sphere at the hovered voxel position",
        )
        .changed()
        {
            session.dispatch(ViewerCommand::SetShowHoverAid(hover_on));
            config.show_hover_aid = hover_on;
            config.save();
        }
        if hover_on {
            let mut hover_r = session.state().hover_radius_voxels;
            if labeled_slider_f32(
                ui,
                "Hover radius",
                &mut hover_r,
                1.0..=10.0,
                |v| format!("{v:.1} vox"),
                false,
                "Radius of the hover marker in voxels",
            ) {
                session.dispatch(ViewerCommand::SetHoverRadius(hover_r));
            }
        }
    }

    ui.add_space(6.0);
    ui.separator();
    section_heading(ui, "Performance");

    let interp_2d_tip = "Texture interpolation mode used for 2D orthogonal slices";
    labeled_row_tip(ui, "2D interpolation", interp_2d_tip, |ui| {
        let cur = if slice_filt == Filtering::Nearest {
            "Nearest"
        } else {
            "Trilinear"
        };
        tip_combo_box(ui, "slice-filt", cur, Some(120.0), interp_2d_tip, |ui| {
            if selectable_item(
                ui,
                slice_filt == Filtering::Nearest,
                "Nearest",
                "Sharp nearest-neighbor voxel sampling",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetSliceFiltering(Filtering::Nearest));
            }
            if selectable_item(
                ui,
                slice_filt == Filtering::Trilinear,
                "Trilinear",
                "Smooth trilinear interpolation between voxels",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetSliceFiltering(Filtering::Trilinear));
            }
        });
    });

    let interp_3d_tip = "Texture interpolation mode used for 3D volume raymarching";
    labeled_row_tip(ui, "3D interpolation", interp_3d_tip, |ui| {
        let cur = if vp.filtering == Filtering::Nearest {
            "Nearest"
        } else {
            "Trilinear"
        };
        tip_combo_box(ui, "vol-filt", cur, Some(120.0), interp_3d_tip, |ui| {
            if selectable_item(
                ui,
                vp.filtering == Filtering::Nearest,
                "Nearest",
                "Sharp nearest-neighbor voxel sampling in 3D",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetFiltering(Filtering::Nearest));
                config.default_filtering = Filtering::Nearest;
                config.save();
            }
            if selectable_item(
                ui,
                vp.filtering == Filtering::Trilinear,
                "Trilinear",
                "Smooth trilinear interpolation in 3D",
            )
            .clicked()
            {
                session.dispatch(ViewerCommand::SetFiltering(Filtering::Trilinear));
                config.default_filtering = Filtering::Trilinear;
                config.save();
            }
        });
    });

    if surface == UiSurface::Desktop {
        let res_tip = "Render resolution scale for the 3D volume viewport";
        labeled_row_tip(ui, "3D resolution", res_tip, |ui| {
            let cur_lbl = if (res_scale - 0.25).abs() < 0.05 {
                "25%"
            } else if (res_scale - 0.50).abs() < 0.05 {
                "50%"
            } else if (res_scale - 0.75).abs() < 0.05 {
                "75%"
            } else {
                "100%"
            };
            tip_combo_box(ui, "res-scale", cur_lbl, Some(120.0), res_tip, |ui| {
                for (val, lbl) in [
                    (0.25f32, "25%"),
                    (0.50, "50%"),
                    (0.75, "75%"),
                    (1.0, "100%"),
                ] {
                    let item_tip = format!("Render 3D volume at {lbl} resolution");
                    if selectable_item(ui, (res_scale - val).abs() < 0.05, lbl, &item_tip).clicked()
                    {
                        session.dispatch(ViewerCommand::SetResolutionScale(val));
                    }
                }
            });
        });

        let mut motion_scale = session.state().interactive_res_scale;
        if tip_checkbox(
            ui,
            &mut motion_scale,
            "75% scale while moving 3D",
            "Temporarily reduce 3D render resolution to 75% during camera movement",
        )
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
        "Number of raymarch samples taken per voxel along each 3D view ray",
    ) {
        session.dispatch(ViewerCommand::SetSamplingRate(spv));
    }

    let jitter_tip = "Stochastic ray jitter to reduce slicing artifacts in 3D rendering";
    labeled_row_tip(ui, "Jitter", jitter_tip, |ui| {
        let cur = match vp.jitter_mode {
            JitterMode::Off => "Off",
            JitterMode::RayOffset => "Ray offset",
            JitterMode::PerSample => "Per sample",
        };
        tip_combo_box(ui, "jitter-mode", cur, Some(120.0), jitter_tip, |ui| {
            for (mode, lbl, tip) in [
                (JitterMode::Off, "Off", "Disable ray jitter"),
                (
                    JitterMode::RayOffset,
                    "Ray offset",
                    "Offset each ray starting position randomly",
                ),
                (
                    JitterMode::PerSample,
                    "Per sample",
                    "Jitter every sample along each 3D ray",
                ),
            ] {
                if selectable_item(ui, vp.jitter_mode == mode, lbl, tip).clicked() {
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
            "Magnitude of stochastic 3D ray jitter",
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
        if labeled_slider_u32(
            ui,
            "Maximum FPS",
            &mut fps,
            1..=120,
            |v| format!("{v}"),
            "Target maximum frame rate during timepoint playback",
        ) {
            session.playback_mut().set_fps(f64::from(fps), cur_t, now);
        }
        let mut cache_ahead = session.playback().cache_ahead();
        if labeled_slider_u32(
            ui,
            "Timepoints cached ahead",
            &mut cache_ahead,
            1..=10,
            |v| format!("{v}"),
            "Number of upcoming timepoints prefetched into memory during playback",
        ) {
            session.playback_mut().set_cache_ahead(cache_ahead);
        }
        with_tooltip(
            ui.label(RichText::new("Playback priority").color(pal.text_secondary)),
            "Choose whether playback prioritizes steady frame timing or maximum spatial detail",
        );
        let pref = session.playback().preference();
        let half_w = ((ui.available_width() - 4.0) * 0.5).max(60.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if segmented_button(
                ui,
                "Cadence",
                pref == PlaybackPreference::Cadence,
                half_w,
                "Favor smooth frame timing by allowing coarser LODs during playback",
            )
            .clicked()
            {
                session
                    .playback_mut()
                    .set_preference(PlaybackPreference::Cadence);
            }
            if segmented_button(
                ui,
                "Quality",
                pref == PlaybackPreference::Quality,
                half_w,
                "Favor higher spatial detail even if playback waits for bricks",
            )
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
        "Ambient fill illumination for 3D isosurface shading",
    );
    light_ch |= labeled_slider_f32(
        ui,
        "Diffuse",
        &mut lighting.diffuse,
        0.0..=1.0,
        |v| format!("{v:.2}"),
        false,
        "Directional diffuse shading strength for 3D isosurfaces",
    );
    light_ch |= labeled_slider_f32(
        ui,
        "Specular",
        &mut lighting.specular,
        0.0..=1.0,
        |v| format!("{v:.2}"),
        false,
        "Specular highlight intensity for 3D isosurfaces",
    );
    let mut detached = !lighting.tied_to_camera;
    if tip_checkbox(
        ui,
        &mut detached,
        "Detach lighting from camera",
        "Use a fixed custom light direction instead of following the 3D camera",
    )
    .changed()
    {
        lighting.tied_to_camera = !detached;
        light_ch = true;
    }
    if detached && show_iso_light_sphere(ui, &mut lighting.direction_view) {
        light_ch = true;
    }
    if light_ch {
        session.dispatch(ViewerCommand::SetLighting(lighting));
    }

    if surface == UiSurface::Desktop {
        ui.add_space(6.0);
        ui.separator();
        section_heading(ui, "Reference");
        let cur = session.state().glass_reference;
        let pkg = session.manifest().glass_reference;
        if let Some(mut gr) = cur {
            let mut ref_changed = false;
            let axis_tip = "Axis around which the coverslip plane is tilted";
            labeled_row_tip(ui, "Rotation axis", axis_tip, |ui| {
                for (axis, tip) in [
                    (ReferenceAxis::Z, "Rotate in XY plane around Z"),
                    (ReferenceAxis::Y, "Tilt in XZ plane around Y"),
                    (ReferenceAxis::X, "Tilt in YZ plane around X"),
                ] {
                    if segmented_button(ui, axis.label(), gr.axis == axis, 28.0, tip).clicked()
                        && gr.axis != axis
                    {
                        gr.axis = axis;
                        ref_changed = true;
                    }
                }
            });
            let angle_tip = "Coverslip tilt angle in degrees (-90° to 90°)";
            labeled_row_tip(ui, "Glass angle", angle_tip, |ui| {
                if tip_drag_value(
                    ui,
                    &mut gr.angle_deg,
                    |dv| {
                        dv.range(-90.0..=90.0)
                            .speed(0.1)
                            .max_decimals(2)
                            .suffix("°")
                    },
                    angle_tip,
                )
                .changed()
                {
                    ref_changed = true;
                }
            });
            if tip_checkbox(
                ui,
                &mut gr.flip_z,
                "Flip Z",
                "Invert axis perpendicular to the coverslip",
            )
            .changed()
            {
                ref_changed = true;
            }
            if ref_changed {
                session.dispatch(ViewerCommand::SetGlassReference(Some(gr.normalized())));
            }
            ui.horizontal(|ui| {
                if pkg.is_some()
                    && cur != pkg
                    && tip_button(
                        ui,
                        "Reset",
                        "Restore the glass reference saved in this dataset package",
                    )
                    .clicked()
                {
                    session.dispatch(ViewerCommand::ResetGlassReference);
                }
                if tip_button(
                    ui,
                    "Clear",
                    "Remove the active glass reference for this session",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetGlassReference(None));
                }
            });
        } else {
            ui.horizontal(|ui| {
                if tip_button(
                    ui,
                    "Set glass reference",
                    "Configure a custom glass coverslip reference frame for this session",
                )
                .clicked()
                {
                    session.dispatch(ViewerCommand::SetGlassReference(Some(GlassReference {
                        axis: ReferenceAxis::Y,
                        angle_deg: 0.0,
                        flip_z: false,
                    })));
                }
                if pkg.is_some()
                    && tip_button(
                        ui,
                        "Reset",
                        "Restore the glass reference saved in this dataset package",
                    )
                    .clicked()
                {
                    session.dispatch(ViewerCommand::ResetGlassReference);
                }
            });
        }
    }
}
