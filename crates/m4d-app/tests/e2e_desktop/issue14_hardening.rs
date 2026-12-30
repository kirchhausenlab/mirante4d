use crate::common::{E2eApp, shared_fixtures, shared_gpu};
use egui::{Key, Modifiers};
use m4d_render::ClipBounds;
use m4d_viewer::{ActiveTool, ViewerCommand};
use std::time::Duration;

#[test]
fn issue14_focus_draft_sidebar_commit_dual_slider_start_popup_and_track_pulse_wait() {
    let fx = shared_fixtures();
    let mut app = E2eApp::new(1280, 900);
    app.step();

    let res_btn = app
        .last_accessible
        .iter()
        .find(|(t, _)| t == "System resources")
        .expect("Start system resources button")
        .1
        .center();
    app.click_pos(res_btn);
    app.step();
    app.step();
    assert!(
        app.find_exact_text("System resources").is_some(),
        "System resources popup must open on Start screen"
    );
    app.click_exact_text("Set up a new dataset");
    app.step();
    assert!(
        app.find_exact_text("System resources").is_none(),
        "Opening Import wizard from Start screen must close system resources popup"
    );

    app.open_package(&fx.series_4d_4);
    app.settle(10);

    app.click_exact_text("Render");
    app.step();
    let draft_a = ClipBounds {
        min_norm: [0.15, 0.15, 0.15],
        max_norm: [0.85, 0.85, 0.85],
    };
    let anchor = egui::pos2(10.0, 10.0);
    app.step_events(
        vec![
            egui::Event::PointerMoved(anchor),
            egui::Event::PointerButton {
                pos: anchor,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    {
        let s = app.app.session_mut().unwrap();
        s.dispatch(ViewerCommand::SetFocusRoiBounds(ClipBounds::default()));
        s.dispatch(ViewerCommand::SetFocusRoiActive(true));
        s.dispatch(ViewerCommand::SetFocusRoiDraftBounds(draft_a));
    }
    app.step_events(
        vec![egui::Event::Key {
            key: Key::Num1,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .focus_roi
            .draft_bounds
            .is_none(),
        "Pressing digit 1 while primary_down is true must commit focus_roi.draft_bounds"
    );
    assert_eq!(app.app.session().unwrap().state().focus_roi.bounds, draft_a);
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: anchor,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );

    app.click_exact_text("Render");
    app.step();
    let settings_pos = app
        .find_exact_text("Settings")
        .expect("Settings sidebar tab")
        .center();
    let draft_b = ClipBounds {
        min_norm: [0.25, 0.25, 0.25],
        max_norm: [0.75, 0.75, 0.75],
    };
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetFocusRoiDraftBounds(draft_b));
    app.step_events(
        vec![
            egui::Event::PointerMoved(settings_pos),
            egui::Event::PointerButton {
                pos: settings_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    assert_eq!(
        app.app.session().unwrap().state().focus_roi.draft_bounds,
        Some(draft_b),
        "draft_bounds must still be live on the press frame before Settings is clicked"
    );
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: settings_pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .focus_roi
            .draft_bounds
            .is_none(),
        "Clicking Settings sidebar tab must commit focus_roi.draft_bounds"
    );
    assert_eq!(app.app.session().unwrap().state().focus_roi.bounds, draft_b);

    let draft_c = ClipBounds {
        min_norm: [0.3, 0.3, 0.3],
        max_norm: [0.7, 0.7, 0.7],
    };
    app.step_events(
        vec![
            egui::Event::PointerMoved(anchor),
            egui::Event::PointerButton {
                pos: anchor,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::SetFocusRoiDraftBounds(draft_c));
    app.step_events(
        vec![egui::Event::PointerButton {
            pos: anchor,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Modifiers::NONE,
        }],
        Modifiers::NONE,
    );
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .focus_roi
            .draft_bounds
            .is_none(),
        "Releasing primary button outside Render tab must commit focus_roi.draft_bounds"
    );
    assert_eq!(app.app.session().unwrap().state().focus_roi.bounds, draft_c);

    let draft_d = ClipBounds {
        min_norm: [0.35, 0.35, 0.35],
        max_norm: [0.65, 0.65, 0.65],
    };
    {
        let s = app.app.session_mut().unwrap();
        assert_ne!(s.state().active_tool, ActiveTool::FocusBox);
        s.dispatch(ViewerCommand::SetFocusRoiDraftBounds(draft_d));
    }
    app.app.enter_vr(shared_gpu()).unwrap();
    assert!(
        app.app
            .session()
            .unwrap()
            .state()
            .focus_roi
            .draft_bounds
            .is_none(),
        "enter_vr must commit focus_roi.draft_bounds even when editing == false"
    );
    assert_eq!(app.app.session().unwrap().state().focus_roi.bounds, draft_d);
    app.app.exit_vr();
    app.step();

    app.app
        .session_mut()
        .unwrap()
        .dispatch(ViewerCommand::ClearFocusRoi);
    app.click_exact_text("Render");
    app.step();
    let clip_x = app
        .find_exact_text("X")
        .expect("Clip X label on Render tab");
    let slider_y = clip_x.bottom() + 14.0;
    let left_pt = egui::pos2(clip_x.left() + 30.0, slider_y);
    app.click_pos(left_pt);
    app.move_pointer(egui::pos2(4.0, 4.0));
    app.step();
    let clip_after_click = app.app.session().unwrap().state().volume_params.clip;
    assert!(
        clip_after_click.min_norm[0] > 0.01,
        "clicking near left side of dual-range slider must move min_norm"
    );
    let fb_after_click = app.read_frame_rgba8();

    app.drag(
        &[
            egui::pos2(left_pt.x + 2.0, slider_y),
            egui::pos2(left_pt.x + 1.0, slider_y),
            left_pt,
        ],
        Modifiers::NONE,
    );
    app.move_pointer(egui::pos2(4.0, 4.0));
    app.step();
    let fb_after_drag_stop = app.read_frame_rgba8();
    let sx0 = (left_pt.x as u32).saturating_sub(12);
    let sx1 = (left_pt.x as u32 + 12).min(app.width - 1);
    let sy0 = (slider_y as u32).saturating_sub(10);
    let sy1 = (slider_y as u32 + 10).min(app.height - 1);
    let mut diff_px = 0usize;
    for y in sy0..=sy1 {
        for x in sx0..=sx1 {
            let idx = ((y * app.width + x) * 4) as usize;
            if fb_after_click[idx..idx + 3] != fb_after_drag_stop[idx..idx + 3] {
                diff_px += 1;
            }
        }
    }
    assert_eq!(
        diff_px, 0,
        "single-click on dual-range slider must clear active_handle so handle renders identically to idle post-drag state"
    );

    {
        let s = app.app.session_mut().unwrap();
        let tr_ch = s.annotations_mut().create_track_channel("Pulse").unwrap();
        let rec = s
            .annotations_mut()
            .tracks_mut()
            .unwrap()
            .create_track(tr_ch.id, Some("P1"), None)
            .unwrap();
        s.annotations_mut()
            .tracks_mut()
            .unwrap()
            .set_point(rec.id, 0, [8.0, 8.0, 8.0])
            .unwrap();
        s.annotations_mut().active_track_id = Some(rec.id);
    }
    app.settle(15);
    app.clock += Duration::from_millis(70);
    app.step_at(app.clock, Vec::new(), Modifiers::NONE, Vec::new());
    assert!(
        !app.app.needs_repaint(),
        "settled selected track must not spin needs_repaint at 1ms"
    );
    let wait = app
        .app
        .next_repaint_wait(app.clock)
        .expect("selected track must schedule periodic pulse wake");
    assert!(
        wait > Duration::from_millis(1) && wait <= Duration::from_millis(66),
        "selected track pulse wait must be >1ms and <=66ms, got {:?}",
        wait
    );

    let _ = shared_gpu();
}
