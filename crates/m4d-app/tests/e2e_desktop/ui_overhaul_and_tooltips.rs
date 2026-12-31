use crate::common::{E2eApp, shared_fixtures};
use egui::{Pos2, Role};
use m4d_app::AppConfig;
use m4d_viewer::{ActiveTool, PanelKind, PlaybackDirection, RoiToolKind, ViewerCommand};

fn assert_all_interactive_nodes_have_descriptions(app: &E2eApp, screen: &str) {
    let mut missing = Vec::new();
    for (role, label, desc, rect) in &app.last_accessible_nodes {
        let is_interactive = matches!(
            role,
            Role::Button
                | Role::CheckBox
                | Role::ComboBox
                | Role::Slider
                | Role::TextInput
                | Role::Tab
                | Role::MenuItem
                | Role::Link
                | Role::RadioButton
                | Role::Switch
        );
        if !is_interactive {
            continue;
        }
        let lbl = label.as_deref().unwrap_or("");
        if lbl == "Close window" || lbl == "Resize panel" {
            continue;
        }
        if rect.width() <= 1.0 || rect.height() <= 1.0 {
            continue;
        }
        let has_desc = desc.as_deref().is_some_and(|d| !d.trim().is_empty());
        if !has_desc {
            missing.push(format!("{role:?}({lbl:?}) at {rect:?}"));
        }
    }
    assert!(
        missing.is_empty(),
        "{screen}: interactive widgets missing tooltip/AccessKit description: {missing:?}"
    );
}

#[test]
fn top_menu_universal_undo_redo_reverse_toggle_and_compact_mouse() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);

    let file_r = app.find_exact_text("File").expect("File");
    for forbidden in ["XY", "XZ", "YZ"] {
        assert!(
            app.last_texts
                .iter()
                .all(|(t, r)| (r.center().y - file_r.center().y).abs() >= 16.0 || t != forbidden),
            "Row 1 must not contain removed {forbidden} layout button"
        );
    }

    assert_eq!(
        app.app.session().unwrap().playback().direction(),
        PlaybackDirection::Forward
    );
    let rev_r = app.find_exact_text("Reverse").expect("Reverse toggle");
    assert!(app.find_exact_text("Forward").is_none());
    app.leave_pointer();
    let frame_rev_off = app.read_frame_rgba8();
    app.click_exact_text("Reverse");
    app.leave_pointer();
    assert_eq!(
        app.app.session().unwrap().playback().direction(),
        PlaybackDirection::Reverse
    );
    assert!(app.find_exact_text("Reverse").is_some());
    let frame_rev_on = app.read_frame_rgba8();
    let rev_box = rev_r.expand(4.0);
    let changed_px = app.count_pixels_in_rect(&frame_rev_on, rev_box, |_| true);
    let mut diff_px = 0usize;
    let x0 = rev_box.left().max(0.0) as u32;
    let x1 = (rev_box.right().ceil() as u32).min(app.width);
    let y0 = rev_box.top().max(0.0) as u32;
    let y1 = (rev_box.bottom().ceil() as u32).min(app.height);
    for y in y0..y1 {
        for x in x0..x1 {
            let a = app.frame_pixel(&frame_rev_off, x, y);
            let b = app.frame_pixel(&frame_rev_on, x, y);
            if u16::from(a[0].abs_diff(b[0]))
                + u16::from(a[1].abs_diff(b[1]))
                + u16::from(a[2].abs_diff(b[2]))
                >= 12
            {
                diff_px += 1;
            }
        }
    }
    assert!(
        changed_px > 0 && diff_px >= 20,
        "Reverse button must stay visually highlighted when ON (diff_px={diff_px})"
    );
    app.click_exact_text("Reverse");
    app.step();
    assert_eq!(
        app.app.session().unwrap().playback().direction(),
        PlaybackDirection::Forward
    );

    app.leave_pointer();
    app.step();
    let mouse_idle = app.find_exact_text("Mouse").expect("Mouse");
    let slices_idle = app.find_exact_text("Slices").expect("Slices");
    let reset_r = app.find_exact_text("Reset View").expect("Reset View");
    let vr_r = app.find_exact_text("Enter VR").expect("Enter VR");
    let help_r = app.find_exact_text("Help").expect("Help");
    assert!(
        help_r.right() < reset_r.left()
            && reset_r.right() < vr_r.left()
            && vr_r.right() < mouse_idle.left()
            && mouse_idle.right() < slices_idle.left(),
        "Row 1 must place Reset View & Enter VR right of Help and only status on the right"
    );
    assert!(
        app.find_exact_text("(—)").is_none(),
        "Mouse readout must not display physical units when idle"
    );

    let xy_c = app.panel_center(PanelKind::Xy);
    app.move_pointer(xy_c);
    app.step();
    let mouse_r = app.find_exact_text("Mouse").expect("Mouse");
    let slices_r = app.find_exact_text("Slices").expect("Slices");
    assert!(
        (mouse_r.left() - mouse_idle.left()).abs() < 0.5,
        "Mouse heading must not move when hovering: idle={mouse_idle:?} hover={mouse_r:?}"
    );
    assert!(
        (slices_r.left() - slices_idle.left()).abs() < 0.5,
        "Slices shifted on hover: idle={slices_idle:?} hover={slices_r:?}"
    );
    let row1_has_unit = app.last_texts.iter().any(|(t, r)| {
        (r.center().y - mouse_r.center().y).abs() < 16.0
            && (t.contains("µm") || t.contains("nm") || t.contains("mm") || t.contains('Å'))
    });
    assert!(
        !row1_has_unit,
        "Row 1 Mouse readout must not include physical units"
    );

    app.click_accessible("Box ROI (Right)");
    app.step();
    let xy = app.panel_rect(PanelKind::Xy);
    let p0 = Pos2::new(xy.left() + xy.width() * 0.3, xy.top() + xy.height() * 0.3);
    let p1 = Pos2::new(xy.left() + xy.width() * 0.65, xy.top() + xy.height() * 0.65);
    app.right_drag(&[p0, p1], egui::Modifiers::NONE);
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_some()
    );

    app.click_accessible("Undo");
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_none(),
        "Row 1 universal Undo button must undo ROI creation"
    );
    app.click_accessible("Redo");
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_some(),
        "Row 1 universal Redo button must redo ROI creation"
    );

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();
    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut().brush_3d = true;
        s.annotations_mut().brush_radius = 10.0;
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, [32.0, 32.0, 16.0], false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
        s.mark_all_dirty();
    }
    app.step();
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .pick_label_at(0, [32, 32, 16])
            .unwrap(),
        1
    );
    app.click_accessible("Undo");
    app.step();
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .pick_label_at(0, [32, 32, 16])
            .unwrap(),
        0,
        "Row 1 universal Undo button must undo Seg stroke"
    );
    app.click_accessible("Redo");
    app.step();
    assert_eq!(
        app.app
            .session_mut()
            .unwrap()
            .annotations_mut()
            .pick_label_at(0, [32, 32, 16])
            .unwrap(),
        1,
        "Row 1 universal Redo button must redo Seg stroke"
    );
}

#[test]
fn sidebar_layout_alignment_resize_restore_and_scrollbar_gutter() {
    let fx = shared_fixtures();
    let mut cfg = AppConfig::default();
    cfg.sidebar_width = 340.0;
    let mut app = E2eApp::with_config(1280, 800, cfg);
    app.open_package(&fx.series_4d_4);

    let file_r = app.find_exact_text("File").expect("File");
    let slices_r = app.find_exact_text("Slices").expect("Slices");
    let ch_tab = app.find_accessible("Channel").expect("Channel tab");
    let render_tab = app.find_accessible("Render").expect("Render tab");
    let settings_tab = app.find_accessible("Settings").expect("Settings tab");

    assert!(
        ch_tab.left() >= slices_r.right() - 1.0,
        "Sidebar must sit to the right of Row 1: slices={slices_r:?} ch_tab={ch_tab:?}"
    );
    assert!(
        (ch_tab.center().y - file_r.center().y).abs() < 1.0,
        "Sidebar tab row must align vertically with Row 1: file={file_r:?} ch_tab={ch_tab:?}"
    );
    assert!(
        (ch_tab.top() - render_tab.top()).abs() < 0.5
            && (ch_tab.bottom() - settings_tab.bottom()).abs() < 0.5
            && (ch_tab.height() - 34.0).abs() < 0.5,
        "Sidebar tab row height must match TOP_ROW_HEIGHT (34px): {ch_tab:?}"
    );
    let initial_sidebar_left = ch_tab.left();
    assert!(
        ((1280.0 - initial_sidebar_left) - 340.0).abs() < 4.0,
        "initial sidebar width must match configured 340px, got {}",
        1280.0 - initial_sidebar_left
    );

    app.resize(640, 480);
    app.step();
    let narrow_ch = app.find_accessible("Channel").expect("Channel at 640px");
    assert!(
        (640.0 - narrow_ch.left()) < 300.0,
        "narrow window must clamp sidebar below 340px"
    );
    assert!(
        (app.app.config.sidebar_width - 340.0).abs() < 1.0,
        "clamping narrow window must preserve saved config.sidebar_width=340, got {}",
        app.app.config.sidebar_width
    );

    app.resize(1280, 800);
    app.step();
    app.step();
    let restored_ch = app
        .find_accessible("Channel")
        .expect("Channel restored at 1280px");
    assert!(
        (restored_ch.left() - initial_sidebar_left).abs() < 2.0,
        "resizing back to wide window must restore sidebar width: {initial_sidebar_left} -> {}",
        restored_ch.left()
    );

    app.click_exact_text("Settings");
    app.resize(1280, 500);
    app.step();
    let interp_r = app
        .find_exact_text("2D interpolation")
        .expect("2D interpolation");
    let right_limit = 1280.0 - 9.0;
    let res_val_r = app.find_exact_text("100%").expect("3D resolution 100%");
    assert!(
        interp_r.right() <= right_limit && res_val_r.right() <= right_limit,
        "Sidebar content must stay clear of right-border scrollbar gutter: interp={interp_r:?} res_val={res_val_r:?}"
    );
}

#[test]
fn render_and_settings_renames_hiding_rules_and_no_crosshairs() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 960);
    app.open_package(&fx.series_4d_4);

    app.click_exact_text("Render");
    app.step();
    assert!(app.find_exact_text("Slice crosshairs").is_none());
    assert!(app.find_exact_text("3D projection").is_some());

    app.click_exact_text("Settings");
    app.step();
    for expected in [
        "Physical unit",
        "Show hover marker",
        "Hover radius",
        "2D interpolation",
        "3D interpolation",
        "3D resolution",
        "Maximum FPS",
        "Timepoints cached ahead",
        "Playback priority",
        "Cadence",
        "Quality",
        "Detach lighting from camera",
    ] {
        assert!(
            app.find_exact_text(expected).is_some(),
            "Settings tab missing expected label {expected:?} in: {}",
            app.all_text_joined()
        );
    }
    for removed in [
        "Hover marker",
        "Slice filtering",
        "3D filtering",
        "3D resolution scale",
        "FPS cap",
        "Cache ahead",
        "Tie to camera",
    ] {
        assert!(
            app.find_exact_text(removed).is_none(),
            "Settings tab must not contain old label {removed:?}"
        );
    }

    let prio_r = app.find_exact_text("Playback priority").unwrap();
    let cad_r = app.find_exact_text("Cadence").unwrap();
    let qual_r = app.find_exact_text("Quality").unwrap();
    assert!(
        prio_r.bottom() <= cad_r.top() + 2.0 && (cad_r.center().y - qual_r.center().y).abs() < 4.0,
        "Playback priority must appear directly above Cadence/Quality"
    );

    assert!(app.app.session().unwrap().state().show_hover_aid);
    assert!(app.find_exact_text("Hover radius").is_some());
    app.click_exact_text("Show hover marker");
    app.step();
    assert!(!app.app.session().unwrap().state().show_hover_aid);
    assert!(
        app.find_exact_text("Hover radius").is_none(),
        "Hover radius must hide when Show hover marker is unchecked"
    );
    app.click_exact_text("Show hover marker");
    app.step();
    assert!(app.find_exact_text("Hover radius").is_some());

    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .volume_params
            .lighting
            .tied_to_camera
    );
    assert!(
        app.find_accessible("Isosurface light direction").is_none(),
        "ISO light sphere must be hidden when Detach lighting from camera is OFF"
    );
    app.click_exact_text("Detach lighting from camera");
    app.step();
    assert!(
        !app.app
            .session()
            .unwrap()
            .state()
            .volume_params
            .lighting
            .tied_to_camera
    );
    assert!(
        app.find_accessible("Isosurface light direction").is_some(),
        "ISO light sphere must appear when Detach lighting from camera is ON"
    );
    app.click_exact_text("Detach lighting from camera");
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .volume_params
            .lighting
            .tied_to_camera
    );
    assert!(app.find_accessible("Isosurface light direction").is_none());
}

#[test]
fn seg_tracks_min_height_eye_left_of_trash_confirm_modal_and_default_opacity() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();

    let seg_ch = app.app.session().unwrap().annotations().seg_channels()[0].clone();
    assert!(
        (seg_ch.opacity - 1.0).abs() < 1e-6,
        "Segmentation default opacity must be 1.0 (100%), got {}",
        seg_ch.opacity
    );
    assert!(app.find_exact_text("100%").is_some());

    let seg_trash = app
        .find_accessible("Remove channel")
        .expect("Seg Remove channel");
    let seg_eye = app
        .last_accessible
        .iter()
        .find(|(lbl, r)| {
            lbl == "Toggle visibility" && (r.center().y - seg_trash.center().y).abs() < 4.0
        })
        .map(|(_, r)| *r)
        .expect("Seg header Toggle visibility");
    assert!(
        (seg_eye.center().y - seg_trash.center().y).abs() < 2.0
            && seg_eye.right() < seg_trash.left(),
        "Seg Eye must sit to the left of Trash: eye={seg_eye:?} trash={seg_trash:?}"
    );

    let seg_below_y_1 = app
        .find_exact_text("Clear label at this timepoint")
        .unwrap()
        .top();
    let seg_hdr_y = app.find_exact_text("Labels").unwrap().bottom();
    let list_h_1 = seg_below_y_1 - seg_hdr_y;
    assert!(
        list_h_1 >= 134.0,
        "Seg 1-row label list must reserve >= 5 rows height (~138px), got {list_h_1}"
    );
    for _ in 0..4 {
        app.click_exact_text("Add label");
        app.step();
    }
    let seg_below_y_5 = app
        .find_exact_text("Clear label at this timepoint")
        .unwrap()
        .top();
    assert!(
        (seg_below_y_5 - seg_below_y_1).abs() < 1.0,
        "Adding up to 5 labels must not jump list height: 1={seg_below_y_1} 5={seg_below_y_5}"
    );
    app.click_exact_text("Add label");
    app.step();
    let seg_below_y_6 = app
        .find_exact_text("Clear label at this timepoint")
        .unwrap()
        .top();
    assert!(
        seg_below_y_6 > seg_below_y_5 + 10.0,
        "Adding 6th label must grow list beyond 5-row min height: 5={seg_below_y_5} 6={seg_below_y_6}"
    );

    app.click_accessible("Remove channel");
    app.step();
    assert!(app.find_exact_text("Remove segmentation channel").is_some());
    app.click_exact_text("Cancel");
    app.step();
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .seg_channels()
            .len(),
        1,
        "Cancel must keep segmentation channel"
    );

    app.click_accessible("Remove channel");
    app.step();
    app.click_exact_text("Remove");
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .seg_channels()
            .is_empty(),
        "Confirming Remove must delete segmentation channel"
    );

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add tracks channel");
    app.step();
    assert!(
        app.find_exact_text("Opacity").is_none(),
        "Tracks sidebar must NOT have an Opacity slider"
    );

    let tr_trash = app
        .find_accessible("Remove channel")
        .expect("Tracks Remove channel");
    let tr_eye = app
        .last_accessible
        .iter()
        .find(|(lbl, r)| {
            lbl == "Toggle visibility" && (r.center().y - tr_trash.center().y).abs() < 4.0
        })
        .map(|(_, r)| *r)
        .expect("Tracks header Toggle visibility");
    assert!(
        (tr_eye.center().y - tr_trash.center().y).abs() < 2.0 && tr_eye.right() < tr_trash.left(),
        "Tracks Eye must sit to the left of Trash: eye={tr_eye:?} trash={tr_trash:?}"
    );

    let tr_below_y_0 = app.find_exact_text("Hovered: --").unwrap().top();
    let tr_hdr_y = app.find_exact_text("Objects").unwrap().bottom();
    let tr_list_h_0 = tr_below_y_0 - tr_hdr_y;
    assert!(
        tr_list_h_0 >= 134.0,
        "Tracks empty object list must reserve >= 5 rows height (~138px), got {tr_list_h_0}"
    );
    for _ in 0..5 {
        app.click_exact_text("Add object");
        app.step();
    }
    let tr_below_y_5 = app.find_exact_text("Hovered: --").unwrap().top();
    assert!(
        (tr_below_y_5 - tr_below_y_0).abs() < 1.0,
        "Adding up to 5 objects must not jump list height: 0={tr_below_y_0} 5={tr_below_y_5}"
    );
    app.click_exact_text("Add object");
    app.step();
    let tr_below_y_6 = app.find_exact_text("Hovered: --").unwrap().top();
    assert!(
        tr_below_y_6 > tr_below_y_5 + 10.0,
        "Adding 6th object must grow list beyond 5-row min height: 5={tr_below_y_5} 6={tr_below_y_6}"
    );

    app.click_accessible("Remove channel");
    app.step();
    assert!(app.find_exact_text("Remove tracks channel").is_some());
    app.click_exact_text("Cancel");
    app.step();
    assert_eq!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .track_channels()
            .len(),
        1
    );
    app.click_accessible("Remove channel");
    app.step();
    app.click_exact_text("Remove");
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .track_channels()
            .is_empty()
    );
}

#[test]
fn universal_tooltips_and_accesskit_descriptions_across_desktop_screens() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.step();

    assert_all_interactive_nodes_have_descriptions(&app, "Start screen");
    let open_card = app.find_accessible("Open a dataset").expect("Open card");
    app.hover_for_tooltip(open_card.center());
    assert!(
        app.find_text_containing("Inspect and load an existing .m4d dataset package")
            .is_some(),
        "hovering Start screen action card must display tooltip: {}",
        app.all_text_joined()
    );

    app.click_accessible("Open a dataset");
    app.step();
    assert_all_interactive_nodes_have_descriptions(&app, "Open dataset screen");
    app.click_exact_text("Back");
    app.step();

    app.click_accessible("Set up a new dataset");
    app.step();
    assert_all_interactive_nodes_have_descriptions(&app, "Import wizard");
    app.click_exact_text("Back");
    app.step();

    app.open_package(&fx.series_4d_4);
    assert_all_interactive_nodes_have_descriptions(&app, "Viewer Channel tab");

    let undo_btn = app.find_accessible("Undo").expect("disabled Undo button");
    app.hover_for_tooltip(undo_btn.center());
    assert!(
        app.find_text_containing("Undo last edit").is_some(),
        "hovering disabled Undo button must show disabled tooltip: {}",
        app.all_text_joined()
    );
    assert_eq!(
        app.find_accessible_description("Undo"),
        Some("Undo last edit (Ctrl+Z)")
    );

    let reset_btn = app.find_exact_text("Reset View").expect("Reset View");
    app.hover_for_tooltip(reset_btn.center());
    assert!(
        app.find_text_containing("Restore starting camera and slice views")
            .is_some(),
        "hovering enabled Reset View button must show tooltip: {}",
        app.all_text_joined()
    );
    app.leave_pointer();

    app.click_exact_text("Render");
    app.step();
    assert_all_interactive_nodes_have_descriptions(&app, "Viewer Render tab");

    app.click_exact_text("Settings");
    app.step();
    assert_all_interactive_nodes_have_descriptions(&app, "Viewer Settings tab");
    let hover_chk = app.find_exact_text("Show hover marker").unwrap();
    app.hover_for_tooltip(hover_chk.center());
    assert!(
        app.find_text_containing("3D cursor sphere").is_some(),
        "hovering Settings checkbox must display tooltip: {}",
        app.all_text_joined()
    );
    app.leave_pointer();

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.step();
    assert_all_interactive_nodes_have_descriptions(&app, "Viewer Seg tab");

    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add tracks channel");
    app.step();
    assert_all_interactive_nodes_have_descriptions(&app, "Viewer Tracks tab");

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
            RoiToolKind::Box,
        )));
    app.click_exact_text("Analyze");
    app.step();
    app.click_exact_text("ROI Manager");
    app.step();
    assert_all_interactive_nodes_have_descriptions(&app, "ROI Manager window");
}
