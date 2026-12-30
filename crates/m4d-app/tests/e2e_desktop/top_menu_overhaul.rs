use crate::common::{E2eApp, shared_fixtures};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect};
use m4d_app::AppConfig;
use m4d_format::PhysicalUnit;
use m4d_render::ClipBounds;
use m4d_testkit::packages::build_4d_series_pkg;
use m4d_viewer::{ActiveTool, PanelKind, RoiToolKind, ViewerCommand};
use std::time::Duration;
use tempfile::tempdir;

fn row1_3d_rects(app: &E2eApp, row_y: f32) -> Vec<Rect> {
    let mut hits: Vec<Rect> = app
        .last_texts
        .iter()
        .filter(|(t, r)| t == "3D" && (r.center().y - row_y).abs() < 16.0)
        .map(|(_, r)| *r)
        .collect();
    hits.sort_by(|a, b| a.left().total_cmp(&b.left()));
    hits
}

fn assert_row1_no_text_overlap(app: &E2eApp, row_y: f32, ctx: &str) {
    let mut visible: Vec<(String, Rect)> = app
        .last_clipped_texts
        .iter()
        .filter_map(|(t, r, clip)| {
            if (r.center().y - row_y).abs() >= 16.0 || t.trim().is_empty() {
                return None;
            }
            let vis = r.intersect(*clip);
            (vis.width() > 1.0 && vis.height() > 1.0).then(|| (t.clone(), vis))
        })
        .collect();
    visible.sort_by(|a, b| a.1.left().total_cmp(&b.1.left()));
    for w in visible.windows(2) {
        let (ref ta, ra) = w[0];
        let (ref tb, rb) = w[1];
        assert!(
            ra.right() <= rb.left() + 1.0,
            "{ctx}: Row 1 clipped texts overlap: {ta:?} {ra:?} vs {tb:?} {rb:?}"
        );
    }
}

fn find_viewer_tab(app: &E2eApp, label: &str) -> Rect {
    app.last_accessible
        .iter()
        .find(|(t, r)| t == label && r.top() < 32.0)
        .map(|(_, r)| *r)
        .unwrap_or_else(|| {
            panic!(
                "viewer tab {label:?} not found in {:?}",
                app.last_accessible
            )
        })
}

#[test]
fn viewer_tabs_always_visible_plus_alignment_global_controls_esc_and_drag_reorder() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.step();

    let new_tab = app
        .find_accessible("New Tab")
        .expect("single Start tab visible in Viewer Tabs bar");
    let close_new_tab = app
        .find_accessible("Close New Tab")
        .expect("close button on Start tab");
    let plus = app
        .find_accessible("New tab")
        .expect("+ button visible in Viewer Tabs bar");
    assert!(
        (new_tab.top() - plus.top()).abs() < 0.5 && (new_tab.bottom() - plus.bottom()).abs() < 0.5,
        "+ button must align vertically with tabs: tab={new_tab:?} plus={plus:?}"
    );
    assert!(
        plus.left() >= close_new_tab.right() - 0.5 && plus.left() - close_new_tab.right() < 10.0,
        "+ button must sit immediately after last tab: tab_close={close_new_tab:?} plus={plus:?}"
    );

    assert!(app.find_accessible("System & app resources").is_none());
    assert!(app.find_accessible("Memory settings").is_none());
    let res = app
        .find_accessible("System resources")
        .expect("system resources button");
    let theme = app
        .find_accessible("Switch to light theme")
        .expect("theme toggle button");
    assert!(
        plus.right() < res.left()
            && res.right() < theme.left()
            && theme.right() <= 1280.0
            && 1280.0 - theme.right() < 24.0,
        "global controls must sit right-aligned in Viewer Tabs bar: plus={plus:?} res={res:?} theme={theme:?}"
    );
    assert_eq!(
        app.last_accessible
            .iter()
            .filter(|(l, _)| l == "System resources")
            .count(),
        1,
        "System resources button must not be duplicated on Start page"
    );

    app.click_accessible("Switch to light theme");
    app.step();
    assert!(app.find_accessible("Switch to dark theme").is_some());
    app.click_accessible("Switch to dark theme");
    app.step();
    assert!(app.find_accessible("Switch to light theme").is_some());

    app.open_package(&fx.multi_2lod);
    app.drop_file(fx.series_4d_4.clone());
    app.settle(20);
    app.click_accessible("New tab");
    app.step();
    let m2_click = find_viewer_tab(&app, "Multi2Lod");
    app.click_pos(m2_click.center());
    app.settle(20);
    assert_eq!(app.app.tab_count(), 3);
    assert_eq!(app.app.active_tab_index(), 0);

    let r_m2 = find_viewer_tab(&app, "Multi2Lod");
    let r_s4d = find_viewer_tab(&app, "Series4D");
    let r_nt = find_viewer_tab(&app, "New Tab");
    assert!(r_m2.left() < r_s4d.left() && r_s4d.left() < r_nt.left());

    app.drag(
        &[
            r_s4d.center(),
            Pos2::new((r_s4d.center().x + r_m2.left()) * 0.5, r_s4d.center().y),
            Pos2::new(r_m2.left() + 4.0, r_m2.center().y),
        ],
        Modifiers::NONE,
    );
    app.step();
    assert_eq!(
        app.app.active_tab_index(),
        1,
        "dragging inactive Series4D before active Multi2Lod must keep Multi2Lod active"
    );
    assert_eq!(
        app.app.session().unwrap().manifest().dataset_name,
        "Multi2Lod"
    );
    assert!(!app.app.has_pending_tab_confirm());
    let r_s4d = find_viewer_tab(&app, "Series4D");
    let r_m2 = find_viewer_tab(&app, "Multi2Lod");
    let r_nt = find_viewer_tab(&app, "New Tab");
    assert!(r_s4d.left() < r_m2.left() && r_m2.left() < r_nt.left());

    app.drag(
        &[
            r_m2.center(),
            Pos2::new((r_m2.center().x + r_nt.right()) * 0.5, r_m2.center().y),
            Pos2::new(r_nt.right() - 4.0, r_nt.center().y),
        ],
        Modifiers::NONE,
    );
    app.step();
    assert_eq!(app.app.active_tab_index(), 2);
    let r_s4d = find_viewer_tab(&app, "Series4D");
    let r_nt = find_viewer_tab(&app, "New Tab");
    let r_m2 = find_viewer_tab(&app, "Multi2Lod");
    assert!(r_s4d.left() < r_nt.left() && r_nt.left() < r_m2.left());

    let fast_start = r_m2.center();
    let fast_end = Pos2::new(r_s4d.left() + 4.0, r_s4d.center().y);
    app.step_events(vec![Event::PointerMoved(fast_start)], Modifiers::NONE);
    app.step_events(
        vec![Event::PointerButton {
            pos: fast_start,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step_events(
        vec![
            Event::PointerMoved(fast_end),
            Event::PointerButton {
                pos: fast_end,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.step();
    assert_eq!(
        app.app.active_tab_index(),
        0,
        "fast 1-frame coalesced drag+release must reorder tab"
    );
    let r_m2 = find_viewer_tab(&app, "Multi2Lod");
    let r_s4d = find_viewer_tab(&app, "Series4D");
    let r_nt = find_viewer_tab(&app, "New Tab");
    assert!(r_m2.left() < r_s4d.left() && r_s4d.left() < r_nt.left());

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
            RoiToolKind::Box,
        )));
    app.step();
    let xy = app.panel_rect(PanelKind::Xy);
    let p0 = Pos2::new(xy.left() + xy.width() * 0.3, xy.top() + xy.height() * 0.3);
    let p1 = Pos2::new(xy.left() + xy.width() * 0.7, xy.top() + xy.height() * 0.7);
    app.ctrl_drag(&[p0, p1]);
    app.step();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_some()
    );

    let drag_origin = r_s4d.center();
    let drag_5_5 = Pos2::new(drag_origin.x + 5.5, drag_origin.y);
    app.step_events(vec![Event::PointerMoved(drag_origin)], Modifiers::NONE);
    app.step_events(
        vec![Event::PointerButton {
            pos: drag_origin,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step_events(vec![Event::PointerMoved(drag_5_5)], Modifiers::NONE);
    app.step_events(
        vec![Event::Key {
            key: Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    app.step_events(
        vec![
            Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Event::PointerButton {
                pos: drag_5_5,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.step();
    assert_eq!(
        app.app.active_tab_index(),
        0,
        "Esc canceling 5.5px drag must not select dragged tab"
    );
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::Roi(RoiToolKind::Box),
        "Esc canceling tab drag must not leak to viewer tool reset"
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_some(),
        "Esc canceling tab drag must not dismiss Active ROI"
    );

    app.click_accessible("System resources");
    app.step();
    assert!(app.find_exact_text("System resources").is_some());
    assert!(app.app.telemetry_active());
    app.key_tap(Key::Escape, Modifiers::NONE);
    app.step();
    assert!(app.find_exact_text("System resources").is_none());
    assert!(!app.app.telemetry_active());
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::Roi(RoiToolKind::Box),
        "Esc closing System resources popover must not leak to viewer handle_keyboard"
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .active_roi()
            .is_some(),
        "Esc closing System resources popover must not dismiss Active ROI"
    );
}

#[test]
fn channel_tabs_hover_scroll_fixed_widths_dirty_star_popup_close_and_auto_reveal() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let r488_base = app.find_accessible("488").expect("488 tab");
    let r560_base = app.find_accessible("560").expect("560 tab");

    for i in 0..10 {
        app.app
            .session_mut()
            .unwrap()
            .create_seg_channel(&format!("Seg {}", i + 1))
            .unwrap();
    }
    app.step();
    app.step();

    let r488_over = app.find_accessible("488").expect("488 tab on overflow");
    let r560_over = app.find_accessible("560").expect("560 tab on overflow");
    assert!(
        (r488_over.width() - r488_base.width()).abs() < 0.5
            && (r560_over.width() - r560_base.width()).abs() < 0.5,
        "overflowing channel strip must not narrow tab widths: 488 {:?}->{:?} 560 {:?}->{:?}",
        r488_base.width(),
        r488_over.width(),
        r560_base.width(),
        r560_over.width()
    );

    let scroll_l = app
        .find_accessible("Scroll channels left")
        .expect("< scroll button on overflow");
    let scroll_r = app
        .find_accessible("Scroll channels right")
        .expect("> scroll button on overflow");
    let slices_idle = app.find_exact_text("Slices").expect("Slices heading");

    app.key_tap(Key::Num1, Modifiers::NONE);
    app.step();
    let x_before_hover = app.find_accessible("488").unwrap().left();

    app.move_pointer(scroll_r.center());
    let x_after_one_hover = app.find_accessible("488").unwrap().left();
    assert!(
        x_after_one_hover < x_before_hover - 0.5,
        "hovering > must scroll tabs on the same frame: {x_before_hover} -> {x_after_one_hover}"
    );

    for _ in 0..220 {
        app.step();
        let cur_l = app.find_accessible("Scroll channels left").unwrap();
        let cur_r = app.find_accessible("Scroll channels right").unwrap();
        let cur_slices = app.find_exact_text("Slices").unwrap();
        assert!((cur_l.left() - scroll_l.left()).abs() < 0.5);
        assert!((cur_r.left() - scroll_r.left()).abs() < 0.5);
        assert!((cur_slices.left() - slices_idle.left()).abs() < 0.5);
    }

    let plus_at_end = app
        .find_accessible("Add annotation channel")
        .expect("+ button at end of scrollable channel list");
    assert!(
        plus_at_end.left() >= scroll_l.right() - 1.0
            && plus_at_end.right() <= scroll_r.left() + 1.0,
        "hovering > must bring + into viewport: plus={plus_at_end:?} viewport=[{}, {}]",
        scroll_l.right(),
        scroll_r.left()
    );
    let x_at_end_1 = app.find_accessible("488").unwrap().left();
    app.step();
    let x_at_end_2 = app.find_accessible("488").unwrap().left();
    assert!((x_at_end_2 - x_at_end_1).abs() < 0.01);

    app.click_pos(plus_at_end.center());
    app.step();
    assert!(
        app.find_exact_text("Add segmentation channel").is_some(),
        "clicking + must open add-annotation menu"
    );

    app.move_pointer(scroll_l.center());
    let mut popup_closed = false;
    for _ in 0..80 {
        app.step();
        if app.find_exact_text("Add segmentation channel").is_none() {
            popup_closed = true;
            break;
        }
    }
    assert!(
        popup_closed,
        "scrolling + off-screen must automatically close the add-annotation popup"
    );

    for _ in 0..220 {
        app.step();
    }
    let r488_back = app.find_accessible("488").unwrap();
    assert!(
        r488_back.left() >= scroll_l.right() - 1.0,
        "hovering < must scroll 488 back into view: {r488_back:?} scroll_l={scroll_l:?}"
    );

    app.leave_pointer();
    app.move_pointer(scroll_r.center());
    for _ in 0..220 {
        app.step();
    }
    app.leave_pointer();
    let r488_off = app.find_accessible("488").unwrap();
    assert!(r488_off.right() < scroll_l.right());

    app.click_accessible("Seg 10");
    app.step();
    app.key_tap(Key::Num1, Modifiers::NONE);
    app.step();
    let r488_revealed = app.find_accessible("488").unwrap();
    assert!(
        r488_revealed.left() >= scroll_l.right() - 1.0
            && r488_revealed.right() <= scroll_r.left() + 1.0,
        "selecting channel 1 via digit key must auto-reveal 488: {r488_revealed:?}"
    );

    let seg_name = app.app.session().unwrap().annotations().seg_channels()[0]
        .name
        .clone();
    let seg_tab_before = app.find_accessible(&seg_name).expect("first seg tab");
    let slices_before_dirty = app.find_exact_text("Slices").unwrap();
    {
        let s = app.app.session_mut().unwrap();
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, [32.0, 32.0, 16.0], false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
    }
    app.step();
    let seg_tab_after = app.find_accessible(&seg_name).expect("first seg tab dirty");
    let slices_after_dirty = app.find_exact_text("Slices").unwrap();
    assert!(
        (seg_tab_after.width() - seg_tab_before.width()).abs() < 0.5,
        "dirty * must not widen seg tab: {} -> {}",
        seg_tab_before.width(),
        seg_tab_after.width()
    );
    assert!((slices_after_dirty.left() - slices_before_dirty.left()).abs() < 0.5);
}

#[test]
fn reserved_lod_space_across_layout_switches() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);

    let slices_4p = app.find_exact_text("Slices").expect("Slices in 4-panel");
    let row_y = slices_4p.center().y;
    let hits_4p = row1_3d_rects(&app, row_y);
    assert_eq!(
        hits_4p.len(),
        1,
        "Row 1 must only show LOD 3D heading without 3D layout button: {hits_4p:?}"
    );
    let vol3d_lod_4p = hits_4p[0];
    assert!(
        app.last_texts
            .iter()
            .all(|(t, r)| (r.center().y - row_y).abs() >= 16.0
                || !matches!(t.as_str(), "XY" | "XZ" | "YZ")),
        "Row 1 must not contain XY/XZ/YZ layout buttons"
    );
    let reset_4p = app.find_exact_text("Reset View").unwrap();
    let vr_4p = app.find_exact_text("Enter VR").unwrap();
    let r488_4p = app.find_accessible("488").unwrap();
    let r560_4p = app.find_accessible("560").unwrap();

    app.click_accessible("Maximize 3D");
    app.step();
    assert!(
        app.find_exact_text("Slices").is_none(),
        "3D-only layout must hide Slices LOD readout"
    );
    let hits_3d = row1_3d_rects(&app, row_y);
    assert_eq!(hits_3d.len(), 1);
    assert!((hits_3d[0].left() - vol3d_lod_4p.left()).abs() < 0.5);
    assert!((app.find_exact_text("Reset View").unwrap().left() - reset_4p.left()).abs() < 0.5);
    assert!((app.find_exact_text("Enter VR").unwrap().left() - vr_4p.left()).abs() < 0.5);
    assert!((app.find_accessible("488").unwrap().left() - r488_4p.left()).abs() < 0.5);
    assert!((app.find_accessible("560").unwrap().left() - r560_4p.left()).abs() < 0.5);

    app.click_accessible("4-panel (3D bottom-right)");
    app.step();
    let xy_panel = app.panel_rect(PanelKind::Xy);
    let xy_max_btn = app
        .last_accessible
        .iter()
        .find(|(lbl, r)| lbl == "Maximize panel" && xy_panel.contains(r.center()))
        .map(|(_, r)| *r)
        .expect("XY panel Maximize button");
    app.click_pos(xy_max_btn.center());
    app.step();
    let slices_xy = app.find_exact_text("Slices").expect("Slices visible in XY");
    let hits_xy = row1_3d_rects(&app, row_y);
    assert!(
        hits_xy.is_empty(),
        "XY-only layout must hide 3D LOD readout, got {hits_xy:?}"
    );
    assert!((slices_xy.left() - slices_4p.left()).abs() < 0.5);
    assert!((app.find_exact_text("Reset View").unwrap().left() - reset_4p.left()).abs() < 0.5);
    assert!((app.find_exact_text("Enter VR").unwrap().left() - vr_4p.left()).abs() < 0.5);
    assert!((app.find_accessible("488").unwrap().left() - r488_4p.left()).abs() < 0.5);
    assert!((app.find_accessible("560").unwrap().left() - r560_4p.left()).abs() < 0.5);

    app.click_accessible("Restore 4-panel");
    app.step();
    assert!((app.find_exact_text("Slices").unwrap().left() - slices_4p.left()).abs() < 0.5);
    let hits_restored = row1_3d_rects(&app, row_y);
    assert_eq!(hits_restored.len(), 1);
    assert!((hits_restored[0].left() - vol3d_lod_4p.left()).abs() < 0.5);
}

#[test]
fn row1_roi_undo_redo_row2_playback_channels_and_compact_mouse_readout() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.series_4d_4);

    let help = app.find_exact_text("Help").expect("Help");
    let roi_line = app
        .find_accessible("Line ROI (Ctrl+Left)")
        .expect("Line ROI button");
    let roi_box = app
        .find_accessible("Box ROI (Ctrl+Left)")
        .expect("Box ROI button");
    let roi_ell = app
        .find_accessible("Ellipse ROI (Ctrl+Left)")
        .expect("Ellipse ROI button");
    let undo_btn = app.find_accessible("Undo").expect("Row 1 Undo button");
    let redo_btn = app.find_accessible("Redo").expect("Row 1 Redo button");
    let mouse = app.find_exact_text("Mouse").expect("Mouse readout");
    let slices = app.find_exact_text("Slices").expect("Slices LOD");
    let reset_view = app.find_exact_text("Reset View").expect("Reset View");
    let enter_vr = app.find_exact_text("Enter VR").expect("Enter VR");

    for r in [
        roi_line, roi_box, roi_ell, undo_btn, redo_btn, mouse, slices, reset_view, enter_vr,
    ] {
        assert!((r.center().y - help.center().y).abs() < 16.0);
    }
    assert!(
        help.right() < reset_view.left()
            && reset_view.right() < enter_vr.left()
            && enter_vr.right() < roi_line.left()
            && roi_line.right() < roi_box.left()
            && roi_box.right() < roi_ell.left()
            && roi_ell.right() < undo_btn.left()
            && undo_btn.right() < redo_btn.left()
            && redo_btn.right() < mouse.left()
            && mouse.right() < slices.left()
    );

    let prev = app
        .find_accessible("Previous frame")
        .expect("Previous frame");
    let play = app.find_accessible("Play").expect("Play");
    let next = app.find_accessible("Next frame").expect("Next frame");
    let rev = app.find_exact_text("Reverse").expect("Reverse toggle");
    let ds_btn = app
        .last_texts
        .iter()
        .find(|(t, r)| t == "Series4D" && (r.center().y - prev.center().y).abs() < 16.0)
        .map(|(_, r)| *r)
        .expect("Dataset name button in Row 2");
    let ch_tab = app.find_accessible("GFP").expect("GFP channel tab");

    assert!(prev.center().y > help.bottom());
    for r in [ds_btn, play, next, rev, ch_tab] {
        assert!((r.center().y - prev.center().y).abs() < 16.0);
    }
    assert!(
        ds_btn.right() < prev.left()
            && prev.right() < play.left()
            && play.right() < next.left()
            && next.right() < rev.left()
            && rev.right() < ch_tab.left()
    );

    let counter_1280 = app.find_exact_text("1/4").expect("1/4 counter");
    let slider_span_1280 = counter_1280.left() - next.right() - 8.0;
    assert!(
        slider_span_1280 >= 106.0,
        "time slider at 1280px must be >= 110px (got span {slider_span_1280})"
    );

    app.resize(1600, 900);
    app.step();
    let next_1600 = app.find_accessible("Next frame").unwrap();
    let counter_1600 = app.find_exact_text("1/4").unwrap();
    let slider_span_1600 = counter_1600.left() - next_1600.right() - 8.0;
    assert!(
        slider_span_1600 >= 216.0,
        "time slider at 1600px must grow to >= 220px (got span {slider_span_1600})"
    );

    app.resize(1280, 800);
    app.step();
    let roi_line_base = app.find_accessible("Line ROI (Ctrl+Left)").unwrap();
    let roi_ell_base = app.find_accessible("Ellipse ROI (Ctrl+Left)").unwrap();
    let rev_base = app.find_exact_text("Reverse").unwrap();
    let mouse_base = app.find_exact_text("Mouse").unwrap();
    let slices_base = app.find_exact_text("Slices").unwrap();
    let xy_probe = app.panel_center(PanelKind::Xy);

    for unit in [
        PhysicalUnit::Angstrom,
        PhysicalUnit::Nanometer,
        PhysicalUnit::Millimeter,
        PhysicalUnit::Micrometer,
    ] {
        app.app
            .session_mut()
            .unwrap()
            .dispatch(ViewerCommand::SetPhysicalUnit(Some(unit)));
        app.leave_pointer();
        app.step();
        assert!(
            app.find_exact_text("(—)").is_none(),
            "Mouse under {unit:?} must not display physical units"
        );
        assert!((app.find_exact_text("Mouse").unwrap().left() - mouse_base.left()).abs() < 0.5);
        app.move_pointer(xy_probe);
        app.step();
        assert!((app.find_exact_text("Mouse").unwrap().left() - mouse_base.left()).abs() < 0.5);
        assert!((app.find_exact_text("Slices").unwrap().left() - slices_base.left()).abs() < 0.5);
        assert!(
            (app.find_accessible("Line ROI (Ctrl+Left)").unwrap().left() - roi_line_base.left())
                .abs()
                < 0.5
        );
        assert!(
            (app.find_accessible("Ellipse ROI (Ctrl+Left)")
                .unwrap()
                .left()
                - roi_ell_base.left())
            .abs()
                < 0.5
        );
        assert!((app.find_exact_text("Reverse").unwrap().left() - rev_base.left()).abs() < 0.5);
    }

    app.leave_pointer();
    app.step();
    let mouse_after_units = app.find_exact_text("Mouse").unwrap();
    app.click_accessible("Box ROI (Ctrl+Left)");
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::Roi(RoiToolKind::Box)
    );
    assert!((app.find_exact_text("Mouse").unwrap().left() - mouse_after_units.left()).abs() < 0.5);
    app.click_accessible("Box ROI (Ctrl+Left)");
    app.step();
    assert_eq!(
        app.app.session().unwrap().state().active_tool,
        ActiveTool::Hand
    );

    app.app
        .session_mut()
        .unwrap()
        .create_seg_channel("Seg 1")
        .unwrap();
    {
        let s = app.app.session_mut().unwrap();
        let dims = s.manifest().dimensions_xyz;
        let center = [
            f64::from(dims[0]) * 0.5,
            f64::from(dims[1]) * 0.5,
            f64::from(dims[2]) * 0.5,
        ];
        s.annotations_mut().brush_3d = true;
        s.annotations_mut().brush_radius = 12.0;
        s.annotations_mut()
            .begin_seg_stroke_3d_sphere(0, center, false)
            .unwrap();
        s.annotations_mut().finish_seg_stroke(false).unwrap();
        s.mark_all_dirty();
    }
    app.settle(15);
    app.leave_pointer();
    app.step();
    let slices_with_seg = app.find_exact_text("Slices").unwrap();

    let xy_center = app.panel_center(PanelKind::Xy);
    app.move_pointer(xy_center);
    app.step();
    let (_, lbl_rect) = app
        .find_text_containing("[Label 1]")
        .expect("hovered segmentation label [Label 1] must appear in Row 1");
    let mouse_hover = app.find_exact_text("Mouse").unwrap();
    assert!(
        (lbl_rect.center().y - mouse_hover.center().y).abs() < 16.0
            && lbl_rect.right() < mouse_hover.left(),
        "hovered seg label must sit in Row 1 left of Mouse: lbl={lbl_rect:?} mouse={mouse_hover:?}"
    );
    assert!(
        (app.find_exact_text("Slices").unwrap().left() - slices_with_seg.left()).abs() < 0.5,
        "hovering seg label must not shift Slices LOD"
    );
    assert!(
        (app.find_accessible("Line ROI (Ctrl+Left)").unwrap().left() - roi_line_base.left()).abs()
            < 0.5
    );
}

#[test]
fn narrow_window_and_wide_sidebar_non_overlap_and_interactive_reachability() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&fx.multi_2lod);
    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetFocusRoiBounds(ClipBounds {
            min_norm: [0.0, 0.0, 0.0],
            max_norm: [0.25, 0.25, 0.5],
        }));
        s.dispatch(ViewerCommand::SetFocusRoiActive(true));
        s.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Roi(
            RoiToolKind::Box,
        )));
    }
    app.settle(30);

    app.resize(960, 640);
    app.step();
    let row1_y = app.find_exact_text("File").expect("File menu").center().y;
    assert_row1_no_text_overlap(&app, row1_y, "960x640");
    assert!(
        app.find_unclipped_exact_text("Exit Focus").is_some(),
        "Exit Focus must remain unclipped at 960x640: {}",
        app.all_text_joined()
    );

    app.resize(640, 480);
    app.step();
    let row1_y = app.find_exact_text("File").expect("File menu").center().y;
    assert_row1_no_text_overlap(&app, row1_y, "640x480");
    for _ in 0..8 {
        if app.find_unclipped_exact_text("Exit Focus").is_some() {
            break;
        }
        app.wheel(Pos2::new(200.0, row1_y), -4.0, Modifiers::SHIFT);
    }
    app.settle(20);
    assert!(
        app.find_unclipped_exact_text("Exit Focus").is_some(),
        "Exit Focus must be reachable by scrolling Row 1 at 640x480: {}",
        app.all_text_joined()
    );

    app.click_exact_text("Exit Focus");
    app.settle(20);
    assert!(
        !app.app.session().unwrap().state().focus_roi.active,
        "Exit Focus must remain clickable at 640x480"
    );

    let dir = tempdir().unwrap();
    let pkg = build_4d_series_pkg(dir.path(), 2);
    let shard_path = pkg.join("shards").join("s000000.bin");
    let orig = std::fs::read(&shard_path).unwrap();
    let corrupt: Vec<u8> = orig.iter().map(|b| b ^ 0xFF).collect();
    std::fs::write(&shard_path, &corrupt).unwrap();

    let mut cfg = AppConfig::default();
    cfg.sidebar_width = 480.0;
    let mut wide_app = E2eApp::with_config(1280, 800, cfg);
    wide_app.open_package(&pkg);
    wide_app.settle(25);
    let row1_y = wide_app.find_exact_text("File").unwrap().center().y;
    assert_row1_no_text_overlap(&wide_app, row1_y, "1280x800 wide sidebar 480px");
    assert!(
        wide_app.find_unclipped_exact_text("Retry").is_some(),
        "Retry must remain unclipped with 480px sidebar: {}",
        wide_app.all_text_joined()
    );

    std::fs::write(&shard_path, &orig).unwrap();
    wide_app.click_exact_text("Retry");
    for _ in 0..40 {
        wide_app.step();
        if wide_app.find_text_containing("failed brick").is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        wide_app.find_text_containing("failed brick").is_none(),
        "clicking Retry with 480px sidebar must recover failed bricks"
    );
}
