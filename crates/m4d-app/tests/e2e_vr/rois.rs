use crate::common::E2eApp;
use crate::{hands_aiming_at_menu, parse_port_and_pin, tls_client_config};
use m4d_annotations::{ActiveRoi, RoiShape};
use m4d_app::{AppConfig, VrMenuTab, draw_vr_in_headset_menu};
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_viewer::{ActiveTool, MemoryBudgets, RoiToolKind, ViewerSession};
use m4d_vr::lan::protocol::{
    ClientMessage, ControllerSample, EyePoseFrustum, PoseInputData, ServerMessage,
    decode_server_message, encode_client_message,
};
use m4d_vr::{KeyboardLayout, VrMenuActions, VrMenuSurface, VrPreferences, VrSliceMode};
use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tungstenite::Message;

#[test]
fn vr_rois_tab_keyboard_clearance_add_clear_confirm_and_async_measure() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let gpu = crate::common::shared_gpu();
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut cfg = AppConfig::default();
    let mut tab = VrMenuTab::Rois;
    let mut actions = VrMenuActions {
        prefs: VrPreferences::default(),
        supports_ar: false,
        slice_mode: VrSliceMode::Off,
        place_slice: false,
        reset_placement: false,
        return_to_desktop: false,
    };
    let mut surface = VrMenuSurface::new(gpu).unwrap();
    let now = Instant::now();

    let (dims, sp) = (
        session.manifest().dimensions_xyz,
        session.manifest().effective_spacing_micrometers(),
    );
    let shape = RoiShape::Line {
        p0: [
            f64::from(dims[0]) * sp[0] * 0.1,
            f64::from(dims[1]) * sp[1] * 0.5,
            f64::from(dims[2]) * sp[2] * 0.5,
        ],
        p1: [
            f64::from(dims[0]) * sp[0] * 0.9,
            f64::from(dims[1]) * sp[1] * 0.5,
            f64::from(dims[2]) * sp[2] * 0.5,
        ],
        thickness_voxels: 1,
    };
    session.annotations_mut().commit_active_roi_edit(
        None,
        Some(ActiveRoi {
            shape,
            timepoint: Some(0),
            linked_saved_id: None,
        }),
    );

    surface
        .keyboard_mut()
        .open_for(egui::Id::unique("test-kb"), KeyboardLayout::Qwerty);
    surface.mark_dirty();
    let mut body_bottom = 0.0f32;
    let mut kb_top = 0.0f32;
    let pixels = surface
        .step_and_render(gpu, None, &ControllerSample::default(), |ui| {
            body_bottom = ui.max_rect().bottom();
            kb_top = ui.ctx().content_rect().bottom() - 232.0;
            draw_vr_in_headset_menu(ui, &mut session, &mut cfg, &mut tab, &mut actions, now);
        })
        .unwrap();
    assert!(pixels.is_some());
    assert!(
        body_bottom <= kb_top + 1.0,
        "VR ROIs tab body must respect 232px virtual keyboard clearance (body_bottom={body_bottom}, kb_top={kb_top})"
    );
    surface.keyboard_mut().close();

    let collect_vr_tab_texts = |sess: &mut ViewerSession,
                                cfg: &mut AppConfig,
                                t: VrMenuTab,
                                acts: &mut VrMenuActions|
     -> Vec<String> {
        let ctx = egui::Context::default();
        let mut tab_local = t;
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(512.0, 640.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    draw_vr_in_headset_menu(ui, sess, cfg, &mut tab_local, acts, now);
                });
            },
        );
        out.textures_delta.clear();
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(txt) => Some(txt.galley.text().to_string()),
                _ => None,
            })
            .collect()
    };

    let rois_texts = collect_vr_tab_texts(&mut session, &mut cfg, VrMenuTab::Rois, &mut actions);
    assert!(
        !rois_texts.iter().any(|s| s == "Labels"),
        "dead 2D Labels checkbox must not appear in VR ROIs tab: {rois_texts:?}"
    );

    let settings_texts =
        collect_vr_tab_texts(&mut session, &mut cfg, VrMenuTab::Settings, &mut actions);
    assert!(settings_texts.iter().any(|s| s == "Bitrate"));
    assert!(settings_texts.iter().any(|s| s == "75% scale while moving"));
    assert!(
        !settings_texts
            .iter()
            .any(|s| s == "Hover marker" || s == "3D resolution scale"),
        "desktop-only settings must stay hidden in VR Settings tab: {settings_texts:?}"
    );

    let seg_ch = session.create_seg_channel("VR Seg").unwrap();
    session.dispatch(m4d_viewer::ViewerCommand::SetSelection(
        m4d_viewer::ChannelSelection::Segmentation(seg_ch.id),
    ));
    session.dispatch(m4d_viewer::ViewerCommand::SetActiveTool(ActiveTool::Seg(
        m4d_viewer::SegToolKind::PaintBrush,
    )));
    let seg_texts = collect_vr_tab_texts(&mut session, &mut cfg, VrMenuTab::Channel, &mut actions);
    assert!(
        !seg_texts.iter().any(|s| s == "2D"),
        "dead 2D brush toggle must stay hidden in VR Seg tab: {seg_texts:?}"
    );

    let tr_ch = session.create_track_channel("VR Tracks").unwrap();
    let tr_rec = session
        .annotations_mut()
        .tracks_mut()
        .unwrap()
        .create_track(tr_ch.id, Some("Cell 1"), None)
        .unwrap();
    session.annotations_mut().active_track_id = Some(tr_rec.id);
    session.dispatch(m4d_viewer::ViewerCommand::SetSelection(
        m4d_viewer::ChannelSelection::Tracks(tr_ch.id),
    ));
    let tr_texts = collect_vr_tab_texts(&mut session, &mut cfg, VrMenuTab::Channel, &mut actions);
    assert!(
        !tr_texts.iter().any(|s| s == "+ Point at Cursor"),
        "desktop 2D cursor button must stay hidden in VR Tracks tab: {tr_texts:?}"
    );

    session.dispatch(m4d_viewer::ViewerCommand::CopyClipToFocusRoi);
    session.dispatch(m4d_viewer::ViewerCommand::SetFocusRoiActive(true));
    let render_texts =
        collect_vr_tab_texts(&mut session, &mut cfg, VrMenuTab::Render, &mut actions);
    assert!(
        render_texts.iter().any(|s| s == "Exit Focus"),
        "VR Render tab must expose Exit Focus when Focus View is active: {render_texts:?}"
    );
    session.dispatch(m4d_viewer::ViewerCommand::ClearFocusRoi);

    session
        .annotations_mut()
        .add_active_roi_to_manager()
        .unwrap();
    assert_eq!(session.annotations().roi_records().len(), 1);
    session.dispatch(m4d_viewer::ViewerCommand::SetActiveTool(ActiveTool::Roi(
        RoiToolKind::Box,
    )));
    assert_eq!(
        session.state().active_tool,
        ActiveTool::Roi(RoiToolKind::Box)
    );

    assert!(session.start_measure_active_roi(false));
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if session.poll_pending_measure_job() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!session.annotations().measure_results.rows.is_empty());

    let mut app = E2eApp::new(1280, 800);
    app.open_package(&pkg);
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .commit_active_roi_edit(
            None,
            Some(ActiveRoi {
                shape,
                timepoint: Some(0),
                linked_saved_id: None,
            }),
        );
    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .add_active_roi_to_manager()
        .unwrap();
    app.click_exact_text("Enter VR");
    app.step();
    let (port, pin) = parse_port_and_pin(&app);
    let cfg_tls = tls_client_config();
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(3)));
    let server_name = ServerName::try_from("localhost").unwrap();
    let conn = ClientConnection::new(Arc::clone(&cfg_tls), server_name).unwrap();
    let tls = StreamOwned::new(conn, tcp);
    let mut ws = tungstenite::client(format!("wss://localhost:{port}/ws"), tls)
        .unwrap()
        .0;
    let mut pin_bytes = [0u8; 6];
    pin_bytes.copy_from_slice(pin.as_bytes());
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::PairRequest {
            pin: pin_bytes,
            supports_h264: false,
            supports_hevc: false,
            supports_ar: false,
        })
        .into(),
    ))
    .unwrap();
    let gen_id = match ws.read().unwrap() {
        Message::Binary(b) => match decode_server_message(&b).unwrap() {
            ServerMessage::PairResponse {
                accepted: true,
                generation,
                ..
            } => generation,
            other => panic!("expected accepted PairResponse, got {other:?}"),
        },
        other => panic!("expected binary pair response, got {other:?}"),
    };
    let head_pos = [0.0, 1.3, 0.3];
    let hands = hands_aiming_at_menu(head_pos);
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::PoseInput(Box::new(PoseInputData {
            generation: gen_id,
            pose_seq: 1,
            timestamp_us: 1000,
            mode_ar: false,
            head_pos,
            head_rot: [0.0, 0.0, 0.0, 1.0],
            eyes: [
                EyePoseFrustum {
                    pos: [-0.032, 1.3, 0.3],
                    ..EyePoseFrustum::default()
                },
                EyePoseFrustum {
                    pos: [0.032, 1.3, 0.3],
                    ..EyePoseFrustum::default()
                },
            ],
            hands,
            reference_reset_seq: 0,
        })))
        .into(),
    ))
    .unwrap();

    let _ = ws
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(25)));
    let mut initial_menu_seq = 0u32;
    for _ in 0..30 {
        app.app.tick_vr(app.gpu, Instant::now());
        while let Ok(Message::Binary(b)) = ws.read() {
            if let Ok(ServerMessage::MenuTexture { menu_seq, .. }) = decode_server_message(&b) {
                initial_menu_seq = initial_menu_seq.max(menu_seq);
            }
        }
        if initial_menu_seq > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(initial_menu_seq > 0);
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::FrameAck {
            generation: gen_id,
            frame_seq: 1,
            shown_timepoint: 0,
            shown_placement_seq: 1,
            menu_seq: initial_menu_seq,
        })
        .into(),
    ))
    .unwrap();

    app.app
        .session_mut()
        .unwrap()
        .annotations_mut()
        .measure_results
        .clear();
    assert!(
        app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .is_empty()
    );
    assert!(
        app.app
            .session_mut()
            .unwrap()
            .start_measure_active_roi(false)
    );

    let mut refreshed_menu_seq = initial_menu_seq;
    for _ in 0..80 {
        app.step();
        app.app.tick_vr(app.gpu, Instant::now());
        while let Ok(Message::Binary(b)) = ws.read() {
            if let Ok(ServerMessage::MenuTexture { menu_seq, .. }) = decode_server_message(&b) {
                refreshed_menu_seq = refreshed_menu_seq.max(menu_seq);
            }
        }
        if app
            .app
            .session()
            .is_some_and(|s| !s.annotations().measure_results.rows.is_empty())
            && refreshed_menu_seq > initial_menu_seq
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !app.app
            .session()
            .unwrap()
            .annotations()
            .measure_results
            .rows
            .is_empty(),
        "VrController::tick_with_ui must poll pending ROI measure job while in VR"
    );
    assert!(
        refreshed_menu_seq > initial_menu_seq,
        "desktop draw_ui must not steal VR measure job completion from triggering a wrist menu refresh"
    );
    app.click_exact_text("Return to desktop");
    app.settle(5);
}
