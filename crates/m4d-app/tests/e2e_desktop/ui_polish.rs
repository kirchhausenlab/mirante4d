use crate::common::{E2eApp, shared_fixtures};
use egui::{Key, Modifiers, Pos2, RawInput, Rect};
use m4d_app::{AppConfig, ThemeMode, VrMenuTab, draw_vr_in_headset_menu};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageWriter, PhysicalUnit,
};
use m4d_render::{Colormap, LightingParams};
use m4d_viewer::{PanelKind, ViewerCommand};
use m4d_vr::{VrMenuActions, VrPreferences, VrSliceMode};
use std::time::Instant;
use tempfile::tempdir;
use uuid::Uuid;

fn assert_hover_changes_pixels(app: &mut E2eApp, rect: Rect, label: &str) {
    app.leave_pointer();
    let idle = app.read_frame_rgba8();
    app.move_pointer(rect.center());
    app.step();
    assert_eq!(
        app.last_cursor_icon,
        egui::CursorIcon::Default,
        "{label} must preserve default arrow cursor"
    );
    let hovered = app.read_frame_rgba8();

    let x0 = (rect.left().floor().max(0.0) as u32).min(app.width.saturating_sub(1));
    let y0 = (rect.top().floor().max(0.0) as u32).min(app.height.saturating_sub(1));
    let x1 = (rect.right().ceil().max(0.0) as u32).min(app.width);
    let y1 = (rect.bottom().ceil().max(0.0) as u32).min(app.height);

    let mut max_diff = 0u8;
    let mut changed_px = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let a = app.frame_pixel(&idle, x, y);
            let b = app.frame_pixel(&hovered, x, y);
            let d = a[0]
                .abs_diff(b[0])
                .max(a[1].abs_diff(b[1]))
                .max(a[2].abs_diff(b[2]));
            if d > 0 {
                changed_px += 1;
                max_diff = max_diff.max(d);
            }
        }
    }
    assert!(
        max_diff >= 8 && changed_px >= 12,
        "{label} hover must produce clear visual highlight (max_diff={max_diff}, changed_px={changed_px})"
    );
}

fn find_scalebar_text_in(app: &E2eApp, panel_rect: Rect) -> Option<(String, Rect)> {
    app.last_texts
        .iter()
        .find(|(t, r)| {
            panel_rect.contains(r.center())
                && (t.ends_with(" µm")
                    || t.ends_with(" nm")
                    || t.ends_with(" mm")
                    || t.ends_with(" Å")
                    || t.ends_with(" cm")
                    || t.ends_with(" voxels"))
        })
        .cloned()
}

#[test]
fn scalebar_fallback_unit_pill_bounds_and_ortho_res_scale_invariance() {
    let dir = tempdir().unwrap();
    let pkg_path = dir.path().join("spaced_no_pref.m4d");
    let dims = [32, 32, 16];
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "ScalebarFallback".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: dims,
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([0.5, 0.5, 1.0]),
        preferred_physical_unit: None,
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: dims,
            scale_xyz: [1, 1, 1],
        }],
        channels: vec![ChannelInfo {
            label: "Ch0".to_string(),
            source_type: "u16".to_string(),
            package_range: [0, 65535],
            source_range: [0.0, 65535.0],
            valid_observed_range: [100.0, 4000.0],
        }],
        packaged_segmentations: vec![],
        shard_count: 0,
    };
    let mut writer = PackageWriter::create(&pkg_path, manifest).unwrap();
    let payload = vec![2000u16; BRICK_PAYLOAD_VOXELS];
    writer
        .write_brick_u16(
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &payload,
        )
        .unwrap();
    let hist = vec![1u64; IntensityType::U16.histogram_bins()];
    let pkg = writer.finish(&[hist], true).unwrap();

    let mut app = E2eApp::new(1280, 800);
    app.open_package(&pkg);
    {
        let s = app.app.session().unwrap();
        assert_eq!(
            s.state().effective_physical_unit(s.manifest()),
            Some(PhysicalUnit::Micrometer)
        );
    }

    let xy_rect = app.panel_rect(PanelKind::Xy);
    let (xy_lbl, xy_lbl_rect) = find_scalebar_text_in(&app, xy_rect).expect("2D XY scalebar text");
    assert!(
        !xy_lbl.ends_with(" voxels"),
        "spaced package with preferred_physical_unit=None must not display voxels, got {xy_lbl:?}"
    );
    assert!(
        xy_lbl_rect.left() >= xy_rect.left() + 8.0 && xy_lbl_rect.right() <= xy_rect.right() - 8.0,
        "scalebar label must not clip outside panel margins: {xy_lbl_rect:?} vs {xy_rect:?}"
    );

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetProjectionOrtho(true));
    app.settle(5);
    let vol_rect = app.panel_rect(PanelKind::Volume3D);
    let (ortho_lbl_full, ortho_rect_full) =
        find_scalebar_text_in(&app, vol_rect).expect("3D Ortho scalebar text at 100%");
    assert!(!ortho_lbl_full.ends_with(" voxels"));

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetResolutionScale(0.25));
    app.settle(5);
    let (ortho_lbl_quarter, ortho_rect_quarter) =
        find_scalebar_text_in(&app, vol_rect).expect("3D Ortho scalebar text at 25%");
    assert_eq!(ortho_lbl_quarter, ortho_lbl_full);
    assert!(
        (ortho_rect_quarter.center().x - ortho_rect_full.center().x).abs() < 1.0,
        "3D Ortho scalebar must be invariant to resolution_scale: {ortho_rect_full:?} vs {ortho_rect_quarter:?}"
    );
}

#[test]
fn button_and_combobox_hover_highlights_with_default_arrow_cursor() {
    let fx = shared_fixtures();
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let mut cfg = AppConfig::default();
        cfg.theme = mode;
        let mut app = E2eApp::with_config(1280, 800, cfg);
        app.open_package(&fx.multi_2lod);
        app.click_exact_text("Invert");
        app.step();
        assert!(app.app.session().unwrap().state().channels[0].invert);

        let auto_r = app
            .find_exact_text("Auto")
            .expect("Auto button")
            .expand(6.0);
        let inv_r = app
            .find_exact_text("Invert")
            .expect("Invert button")
            .expand(6.0);
        let roi_line_r = app
            .find_accessible("Line ROI (Ctrl+Left)")
            .expect("Line ROI button")
            .expand(2.0);
        let reset_view_r = app
            .find_exact_text("Reset View")
            .expect("Reset View button")
            .expand(4.0);

        assert_hover_changes_pixels(&mut app, auto_r, "Auto");
        assert_hover_changes_pixels(&mut app, inv_r, "selected Invert");
        assert_hover_changes_pixels(&mut app, roi_line_r, "top-bar Line ROI");
        assert_hover_changes_pixels(&mut app, reset_view_r, "Reset View");

        app.click_exact_text("Render");
        app.step();
        let proj_row = app.find_exact_text("3D projection").expect("3D projection");
        let combo_r = app
            .last_texts
            .iter()
            .find(|(t, r)| t == "Perspective" && (r.center().y - proj_row.center().y).abs() < 12.0)
            .map(|(_, r)| *r)
            .expect("3D projection combo");
        app.click_pos(combo_r.center());
        app.step();
        let popup_opt = app
            .last_texts
            .iter()
            .rfind(|(t, r)| t == "Perspective" && r.center().y > proj_row.center().y)
            .map(|(_, r)| *r)
            .expect("selected Perspective ComboBox option");
        assert_hover_changes_pixels(&mut app, popup_opt.expand(3.0), "selected ComboBox option");
    }
}

#[test]
fn unified_sliders_alignment_drag_playback_and_keyboard_stepping() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);

    let min_rect = app.find_exact_text("Minimum").expect("Minimum");
    let max_rect = app.find_exact_text("Maximum").expect("Maximum");
    let op_rect = app.find_exact_text("Opacity").expect("Opacity");
    let x_left = op_rect.left() + 6.0;
    let x_right = max_rect.right() - 6.0;
    let op_y = op_rect.bottom() + 11.0;

    app.drag(
        &[
            Pos2::new(x_right, op_y),
            Pos2::new(x_left + (x_right - x_left) * 0.4, op_y),
        ],
        Modifiers::NONE,
    );
    let op_after_drag = app.app.session().unwrap().state().channels[0].opacity;
    assert!(
        (op_after_drag - 0.4).abs() < 0.08,
        "Opacity slider drag must set ~0.40, got {op_after_drag}"
    );

    let gamma_rect = app.find_exact_text("Gamma").expect("Gamma");
    let gamma_y = gamma_rect.bottom() + 11.0;
    app.drag(
        &[
            Pos2::new((x_left + x_right) * 0.5, gamma_y),
            Pos2::new(x_left + (x_right - x_left) * 0.75, gamma_y),
        ],
        Modifiers::NONE,
    );
    let gamma_after = app.app.session().unwrap().state().channels[0].gamma;
    assert!(
        gamma_after > 2.0 && gamma_after < 5.0,
        "logarithmic Gamma slider at 0.75 must land near sqrt(10)~3.16, got {gamma_after}"
    );

    let t_slider = app
        .find_accessible("Current timepoint")
        .expect("playback timepoint slider");
    assert_eq!(app.app.session().unwrap().state().timepoint, 0);
    app.drag(
        &[
            Pos2::new(t_slider.left() + 8.0, t_slider.center().y),
            Pos2::new(t_slider.right() - 8.0, t_slider.center().y),
        ],
        Modifiers::NONE,
    );
    assert_eq!(
        app.app.session().unwrap().state().timepoint,
        3,
        "playback scrubber drag to right end must seek to last frame"
    );

    let op_before_kb = app.app.session().unwrap().state().channels[0].opacity;
    app.click_pos(Pos2::new(min_rect.left() + 20.0, min_rect.bottom() + 12.0));
    for _ in 0..6 {
        app.key_tap(Key::Tab, Modifiers::NONE);
    }
    app.step();
    app.step();
    app.key_tap(Key::ArrowLeft, Modifiers::NONE);
    let after_left = app.app.session().unwrap().state().channels[0].opacity;
    assert!(
        after_left < op_before_kb - 1e-4,
        "ArrowLeft on focused Opacity slider must decrease opacity: {op_before_kb} -> {after_left}"
    );
    app.key_tap(Key::ArrowRight, Modifiers::NONE);
    let after_right = app.app.session().unwrap().state().channels[0].opacity;
    assert!(
        after_right > after_left + 1e-4,
        "focused Opacity slider must keep focus after ArrowLeft so ArrowRight steps back up: {op_before_kb} -> {after_left} -> {after_right}"
    );
}

#[test]
fn channel_color_lut_popover_tab_swatches_and_histogram_ramp_opacity() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);
    app.click_exact_text("Reset");
    app.settle(5);

    assert!(!app.app.session().unwrap().state().histogram_log_scale);
    assert!(app.find_exact_text("Log").is_none());
    assert!(app.find_exact_text("LUT").is_none());
    let rescale_r = app
        .find_exact_text("Rescale sliders")
        .expect("Rescale sliders checkbox");
    let log_r = app
        .find_exact_text("Log scale")
        .expect("Log scale checkbox");
    assert!(
        (rescale_r.center().y - log_r.center().y).abs() < 4.0,
        "Rescale sliders and Log scale checkboxes must share one row"
    );

    let swatch_rect = app.find_accessible("Color").expect("channel swatch");
    app.click_pos(swatch_rect.center());
    app.step();
    assert!(app.find_exact_text("Tint").is_some());
    assert!(app.find_exact_text("Colormap").is_some());

    let h_lbl = app.find_exact_text("H").expect("H label");
    let s_lbl = app.find_exact_text("S").expect("S label");
    assert!(
        (h_lbl.center().x - s_lbl.center().x).abs() <= 2.0,
        "H and S labels must align: {h_lbl:?} vs {s_lbl:?}"
    );
    let pop_frame = app.read_frame_rgba8();
    let field_bounds = |y: u32, start_x: u32| -> (u32, u32) {
        let bg = app.frame_pixel(&pop_frame, start_x, y);
        let mut first = None;
        let mut last = None;
        for x in start_x..(start_x + 110).min(app.width) {
            let p = app.frame_pixel(&pop_frame, x, y);
            let diff = p[0]
                .abs_diff(bg[0])
                .max(p[1].abs_diff(bg[1]))
                .max(p[2].abs_diff(bg[2]));
            if diff >= 8 {
                if first.is_none() {
                    first = Some(x);
                }
                last = Some(x);
            }
        }
        (
            first.expect("field left edge"),
            last.expect("field right edge"),
        )
    };
    let scan_x = (h_lbl.right() + 2.0) as u32;
    let (h_l, h_r) = field_bounds(h_lbl.center().y as u32, scan_x);
    let (s_l, s_r) = field_bounds(s_lbl.center().y as u32, scan_x);
    assert!(
        h_l.abs_diff(s_l) <= 1 && h_r.abs_diff(s_r) <= 1,
        "H and S DragValue fields must have identical left/right alignment: H=[{h_l},{h_r}] S=[{s_l},{s_r}]"
    );

    app.click_exact_text("Colormap");
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().channels[0].colormap,
        Colormap::Tint,
        "switching to Colormap tab must not mutate colormap until a map is clicked"
    );
    let viridis_sq = app.find_accessible("Viridis").expect("Viridis square");
    let magma_sq = app.find_accessible("Magma").expect("Magma square");
    assert!(
        (viridis_sq.width() - 26.0).abs() <= 1.0
            && (viridis_sq.height() - 26.0).abs() <= 1.0
            && (viridis_sq.center().y - magma_sq.center().y).abs() <= 1.0
    );

    app.click_pos(viridis_sq.center());
    app.settle(3);
    assert_eq!(
        app.app.session().unwrap().state().channels[0].colormap,
        Colormap::Viridis
    );

    let vir_frame = app.read_frame_rgba8();
    let sw_l = app.frame_pixel(
        &vir_frame,
        (swatch_rect.left() + 3.0) as u32,
        swatch_rect.center().y as u32,
    );
    let sw_r = app.frame_pixel(
        &vir_frame,
        (swatch_rect.right() - 3.0) as u32,
        swatch_rect.center().y as u32,
    );
    assert!(
        sw_l[2] > sw_l[1] && sw_r[0] > 180 && sw_r[1] > 180 && sw_r[2] < 100,
        "sidebar swatch must render Viridis gradient: left={sw_l:?} right={sw_r:?}"
    );

    let ch_tab = app.find_accessible("488").expect("channel 0 tab");
    let tab_l = app.frame_pixel(
        &vir_frame,
        (ch_tab.left() + 7.0) as u32,
        ch_tab.center().y as u32,
    );
    let tab_r = app.frame_pixel(
        &vir_frame,
        (ch_tab.left() + 17.0) as u32,
        ch_tab.center().y as u32,
    );
    assert!(
        tab_l[2] > tab_l[1] && tab_r[0] > 140 && tab_r[1] > 180 && tab_r[2] < 110,
        "top channel tab swatch must render 14x14 Viridis gradient: left={tab_l:?} right={tab_r:?}"
    );

    app.click_exact_text("Tint");
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().channels[0].colormap,
        Colormap::Tint,
        "clicking Tint tab while on a colormap must immediately restore Colormap::Tint"
    );
    app.key_tap(Key::Escape, Modifiers::NONE);
    app.step();

    let auto_rect = app.find_exact_text("Auto").expect("Auto");
    let reset_rect = app.find_exact_text("Reset").expect("Reset");
    let hist_bottom = auto_rect.top() - 18.0;
    let hist_y = (hist_bottom - 20.0) as u32;
    let hist_mid_x = ((auto_rect.left() + reset_rect.right()) * 0.5) as u32;
    let hist_right_x = (reset_rect.right() - 4.0) as u32;

    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetHistogramLogScale(true));
        s.dispatch(ViewerCommand::SetChannelColormap {
            ch: 0,
            colormap: Colormap::Viridis,
        });
        s.dispatch(ViewerCommand::SetChannelOpacity {
            ch: 0,
            opacity: 1.0,
        });
    }
    app.settle(3);
    let frame_vir_hi = app.read_frame_rgba8();
    let bar_x = (hist_mid_x..=hist_right_x)
        .rev()
        .find(|&x| {
            let p = app.frame_pixel(&frame_vir_hi, x, hist_y);
            p[1] > p[2] + 25
        })
        .expect("populated Viridis high-end histogram bar in right half");
    let px_norm = app.frame_pixel(&frame_vir_hi, bar_x, hist_y);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelInvert {
            ch: 0,
            invert: true,
        });
    app.settle(3);
    let frame_vir_inv = app.read_frame_rgba8();
    let px_inv = app.frame_pixel(&frame_vir_inv, bar_x, hist_y);
    assert!(
        px_norm[1] > px_norm[2] + 25 && px_inv[2] > px_inv[1],
        "window-mapped Colormap histogram bars must flip color on Invert: normal={px_norm:?} inv={px_inv:?}"
    );

    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetChannelInvert {
            ch: 0,
            invert: false,
        });
        s.dispatch(ViewerCommand::SetChannelColormap {
            ch: 0,
            colormap: Colormap::Tint,
        });
        s.dispatch(ViewerCommand::SetChannelOpacity {
            ch: 0,
            opacity: 1.0,
        });
    }
    app.settle(3);
    let frame_op1 = app.read_frame_rgba8();
    let px_op1 = app.frame_pixel(&frame_op1, bar_x, hist_y);

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetChannelOpacity {
            ch: 0,
            opacity: 0.0,
        });
    app.settle(3);
    let frame_op0 = app.read_frame_rgba8();
    let px_op0 = app.frame_pixel(&frame_op0, bar_x, hist_y);
    assert!(
        px_op1[1] > px_op0[1] + 35,
        "histogram bar must fade with Opacity slider: op1={px_op1:?} op0={px_op0:?}"
    );
    assert!(
        px_op0[0] > 32 && px_op0[1] > 36 && px_op0[2] > 38,
        "histogram must keep visible neutral silhouette at opacity=0%: got {px_op0:?}"
    );
}

#[test]
fn render_settings_reorganization_and_iso_ambient_zero_default() {
    assert_eq!(LightingParams::default().ambient, 0.0);

    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .state()
            .volume_params
            .lighting
            .ambient,
        0.0
    );

    app.click_exact_text("Render");
    app.step();
    assert!(app.find_exact_text("3D background").is_some());
    assert!(app.find_exact_text("3D projection").is_some());
    assert!(app.find_exact_text("Clipping").is_some());
    assert!(app.find_exact_text("2D interpolation").is_none());
    assert!(app.find_exact_text("3D interpolation").is_none());
    assert!(app.find_exact_text("Performance").is_none());
    assert!(app.find_exact_text("ISO lighting").is_none());

    app.click_exact_text("Settings");
    app.step();
    assert!(app.find_exact_text("2D interpolation").is_some());
    assert!(app.find_exact_text("3D interpolation").is_some());
    assert!(app.find_exact_text("Performance").is_some());
    assert!(app.find_exact_text("Playback").is_some());
    assert!(app.find_exact_text("Maximum FPS").is_some());
    assert!(app.find_exact_text("Quality").is_some());
    assert!(app.find_exact_text("ISO lighting").is_some());
    assert!(app.find_exact_text("3D background").is_none());

    let ctx = egui::Context::default();
    let session = app.app.session_mut().unwrap();
    let mut config = AppConfig::default();
    let now = Instant::now();
    let mut collect_vr_tab = |tab: &mut VrMenuTab, session: &mut m4d_viewer::ViewerSession| {
        let mut actions = VrMenuActions {
            prefs: VrPreferences::default(),
            supports_ar: true,
            slice_mode: VrSliceMode::Off,
            place_slice: false,
            reset_placement: false,
            return_to_desktop: false,
        };
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(512.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                draw_vr_in_headset_menu(ui, session, &mut config, tab, &mut actions, now);
            },
        );
        let mut texts = Vec::new();
        for cs in &output.shapes {
            if let egui::Shape::Text(t) = &cs.shape {
                texts.push(t.galley.text().to_string());
            }
        }
        output.textures_delta.clear();
        texts
    };

    let mut vr_render = VrMenuTab::Render;
    let render_texts = collect_vr_tab(&mut vr_render, session);
    assert!(render_texts.iter().any(|t| t == "Clipping"));
    assert!(!render_texts.iter().any(|t| t == "2D interpolation"));
    assert!(!render_texts.iter().any(|t| t == "Performance"));
    assert!(!render_texts.iter().any(|t| t == "ISO lighting"));
    assert!(!render_texts.iter().any(|t| t == "3D background"));

    let mut vr_settings = VrMenuTab::Settings;
    let settings_texts = collect_vr_tab(&mut vr_settings, session);
    assert!(settings_texts.iter().any(|t| t == "2D interpolation"));
    assert!(settings_texts.iter().any(|t| t == "3D interpolation"));
    assert!(settings_texts.iter().any(|t| t == "Performance"));
    assert!(settings_texts.iter().any(|t| t == "ISO lighting"));
    assert!(!settings_texts.iter().any(|t| t == "3D background"));
}
