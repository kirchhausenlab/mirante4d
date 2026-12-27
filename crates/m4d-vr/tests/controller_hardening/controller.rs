use crate::{AcceptAnyCert, hand_with_tip_at, shared_gpu};
use glam::DVec3;
use m4d_render::VolumeRenderer;
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_viewer::{
    ActiveTool, ChannelSelection, MemoryBudgets, SegToolKind, ViewerCommand, ViewerSession,
};
use m4d_vr::lan::protocol::{
    ClientMessage, ServerMessage, decode_server_message, encode_client_message,
};
use m4d_vr::{
    BTN_GRIP, BTN_TRIGGER, ControllerSample, EyePoseFrustum, PoseInputData, VrCompression,
    VrController, VrPreferences, VrSessionState,
};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tungstenite::Message;

#[test]
fn vr_controller_suspended_passthrough_slice_confirm_drag_return_and_disconnect() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let gpu = shared_gpu();
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, 128 * 1024 * 1024).unwrap();
    let seg_ch = session
        .annotations_mut()
        .create_seg_channel("VR Seg")
        .unwrap();
    session.dispatch(ViewerCommand::SetSelection(ChannelSelection::Segmentation(
        seg_ch.id,
    )));
    session.dispatch(ViewerCommand::SetActiveTool(ActiveTool::Seg(
        SegToolKind::PaintBrush,
    )));
    session.annotations_mut().brush_radius = 2.0;

    let mut vr = VrController::new(VrPreferences {
        compression: VrCompression::LosslessZstd,
        eye_size: 512,
        passthrough: false,
        ..VrPreferences::default()
    });
    let pairing = vr
        .start_lan_on(
            gpu,
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            None,
        )
        .unwrap();

    let _ = rustls::crypto::ring::default_provider().install_default();
    let tls_cfg = Arc::new(
        ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptAnyCert))
            .with_no_client_auth(),
    );
    let tcp = TcpStream::connect(("127.0.0.1", pairing.port)).unwrap();
    let _ = tcp.set_read_timeout(Some(Duration::from_millis(50)));
    let conn = ClientConnection::new(tls_cfg, ServerName::try_from("localhost").unwrap()).unwrap();
    let (mut ws, _) = tungstenite::client(
        format!("wss://127.0.0.1:{}/ws", pairing.port),
        StreamOwned::new(conn, tcp),
    )
    .unwrap();

    let mut pin_bytes = [0u8; 6];
    pin_bytes.copy_from_slice(pairing.pin.as_bytes());
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::PairRequest {
            pin: pin_bytes,
            supports_h264: false,
            supports_hevc: false,
            supports_ar: true,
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
            other => panic!("unexpected pair resp: {other:?}"),
        },
        other => panic!("unexpected msg: {other:?}"),
    };

    let send_pose = |ws: &mut tungstenite::WebSocket<StreamOwned<ClientConnection, TcpStream>>,
                     pose_seq: u32,
                     mode_ar: bool,
                     hands: [ControllerSample; 2]| {
        ws.send(Message::Binary(
            encode_client_message(&ClientMessage::PoseInput(Box::new(PoseInputData {
                generation: gen_id,
                pose_seq,
                timestamp_us: u64::from(pose_seq) * 16_000,
                mode_ar,
                head_pos: [0.0, 1.5, 0.0],
                head_rot: [0.0, 0.0, 0.0, 1.0],
                eyes: [EyePoseFrustum::default(); 2],
                hands,
                reference_reset_seq: 0,
            })))
            .into(),
        ))
        .unwrap();
    };
    let send_ev = |ws: &mut tungstenite::WebSocket<StreamOwned<ClientConnection, TcpStream>>,
                   kind: u8| {
        ws.send(Message::Binary(
            encode_client_message(&ClientMessage::SessionEvent {
                generation: gen_id,
                kind,
            })
            .into(),
        ))
        .unwrap();
    };

    send_ev(&mut ws, 2);
    for _ in 0..20 {
        vr.tick(gpu, &mut session, &mut renderer, Instant::now());
        if vr.preferences().passthrough {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(vr.preferences().passthrough);
    assert!(vr.status().passthrough_active);

    send_ev(&mut ws, 1);
    send_pose(&mut ws, 1, false, [ControllerSample::default(); 2]);
    let mut clock = Instant::now();
    let mut first_frame = None;
    for _ in 0..40 {
        clock += Duration::from_millis(30);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        while let Ok(Message::Binary(b)) = ws.read() {
            if let Ok(ServerMessage::StereoFrame(sf)) = decode_server_message(&b) {
                first_frame = Some(sf);
            }
        }
        if first_frame.is_some() && vr.rig().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let sf = first_frame.expect("initial stereo frame");
    assert!(!vr.preferences().passthrough);

    let mut req_ar = vr.preferences();
    req_ar.passthrough = true;
    vr.set_preferences(req_ar);
    send_pose(&mut ws, 2, false, [ControllerSample::default(); 2]);
    for _ in 0..8 {
        clock += Duration::from_millis(30);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(
        vr.preferences().passthrough,
        "stale Pose(mode_ar=false) must not clobber pending desktop passthrough switch"
    );
    send_ev(&mut ws, 1);
    for _ in 0..10 {
        clock += Duration::from_millis(30);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        if !vr.preferences().passthrough {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(!vr.preferences().passthrough);
    while ws.read().is_ok() {}

    send_pose(&mut ws, 3, false, [ControllerSample::default(); 2]);
    let mut sync_frame = None;
    for _ in 0..30 {
        clock += Duration::from_millis(600);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        while let Ok(Message::Binary(b)) = ws.read() {
            if let Ok(ServerMessage::StereoFrame(sf2)) = decode_server_message(&b) {
                sync_frame = Some(sf2);
            }
        }
        if sync_frame.is_some() && vr.status().fps > 0.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    let sf_sync = sync_frame.unwrap_or(sf);
    assert!(vr.status().fps > 0.0);
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::FrameAck {
            generation: gen_id,
            frame_seq: sf_sync.frame_seq,
            shown_timepoint: sf_sync.timepoint,
            shown_placement_seq: sf_sync.placement_seq,
            menu_seq: 1,
        })
        .into(),
    ))
    .unwrap();
    for _ in 0..8 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }

    let center_room = vr
        .rig()
        .unwrap()
        .dataset_to_room(DVec3::new(32.5, 32.5, 32.5));
    let left_idle = hand_with_tip_at(DVec3::new(-0.4, 1.2, -0.5), 0);

    vr.set_preferences(vr.preferences());
    let mut triggered_place = false;
    vr.tick_with_ui(
        gpu,
        &mut session,
        &mut renderer,
        clock,
        |_ui, _sess, actions| {
            if !triggered_place {
                actions.place_slice = true;
                triggered_place = true;
            }
        },
    );
    assert!(triggered_place);
    send_pose(
        &mut ws,
        4,
        false,
        [left_idle, hand_with_tip_at(center_room, 0)],
    );
    for _ in 0..8 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }
    send_pose(
        &mut ws,
        5,
        false,
        [left_idle, hand_with_tip_at(center_room, BTN_TRIGGER)],
    );
    for _ in 0..8 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(!session.annotations().has_active_seg_stroke());

    send_pose(
        &mut ws,
        6,
        false,
        [left_idle, hand_with_tip_at(center_room, 0)],
    );
    for _ in 0..6 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }
    send_pose(
        &mut ws,
        7,
        false,
        [
            left_idle,
            hand_with_tip_at(center_room, BTN_GRIP | BTN_TRIGGER),
        ],
    );
    for _ in 0..8 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(
        !session.annotations().has_active_seg_stroke(),
        "right-grip slice drag must block authoring"
    );

    send_pose(
        &mut ws,
        8,
        false,
        [left_idle, hand_with_tip_at(center_room, 0)],
    );
    for _ in 0..6 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }
    send_pose(
        &mut ws,
        9,
        false,
        [left_idle, hand_with_tip_at(center_room, BTN_TRIGGER)],
    );
    for _ in 0..20 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        if session.annotations().has_active_seg_stroke() {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(session.annotations().has_active_seg_stroke());

    send_ev(&mut ws, 3);
    for _ in 0..20 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        if vr.status().state == VrSessionState::Suspended {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(vr.status().state, VrSessionState::Suspended);
    assert_eq!(vr.status().fps, 0.0);
    assert!(!session.annotations().has_active_seg_stroke());
    let frames_at_suspend = vr.status().frame_count;
    send_pose(
        &mut ws,
        10,
        false,
        [left_idle, hand_with_tip_at(center_room, 0)],
    );
    for _ in 0..8 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(vr.status().state, VrSessionState::Suspended);
    assert_eq!(vr.status().frame_count, frames_at_suspend);
    while ws.read().is_ok() {}

    send_ev(&mut ws, 4);
    for _ in 0..20 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        if vr.status().state == VrSessionState::Active {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(vr.status().state, VrSessionState::Active);

    send_pose(
        &mut ws,
        11,
        false,
        [left_idle, hand_with_tip_at(center_room, 0)],
    );
    let mut resumed_frame = None;
    for _ in 0..30 {
        clock += Duration::from_millis(600);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        while let Ok(Message::Binary(b)) = ws.read() {
            if let Ok(ServerMessage::StereoFrame(sf3)) = decode_server_message(&b) {
                resumed_frame = Some(sf3);
            }
        }
        if resumed_frame.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    let sf3 = resumed_frame.expect("frame after resume");
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::FrameAck {
            generation: gen_id,
            frame_seq: sf3.frame_seq,
            shown_timepoint: sf3.timepoint,
            shown_placement_seq: sf3.placement_seq,
            menu_seq: 2,
        })
        .into(),
    ))
    .unwrap();
    for _ in 0..8 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }

    send_pose(
        &mut ws,
        12,
        false,
        [left_idle, hand_with_tip_at(center_room, BTN_TRIGGER)],
    );
    for _ in 0..20 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        if session.annotations().has_active_seg_stroke() {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(session.annotations().has_active_seg_stroke());

    send_ev(&mut ws, 5);
    for _ in 0..20 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        if vr.status().state == VrSessionState::Connecting {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(vr.status().state, VrSessionState::Connecting);
    assert_eq!(vr.status().fps, 0.0);
    assert!(!session.annotations().has_active_seg_stroke());
    while ws.read().is_ok() {}

    send_ev(&mut ws, 1);
    send_pose(
        &mut ws,
        13,
        false,
        [left_idle, hand_with_tip_at(center_room, 0)],
    );
    let mut frame4 = None;
    for _ in 0..30 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        while let Ok(Message::Binary(b)) = ws.read() {
            if let Ok(ServerMessage::StereoFrame(sf4)) = decode_server_message(&b) {
                frame4 = Some(sf4);
            }
        }
        if frame4.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    let sf4 = frame4.expect("frame after re-enter");
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::FrameAck {
            generation: gen_id,
            frame_seq: sf4.frame_seq,
            shown_timepoint: sf4.timepoint,
            shown_placement_seq: sf4.placement_seq,
            menu_seq: 3,
        })
        .into(),
    ))
    .unwrap();
    for _ in 0..8 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }

    send_pose(
        &mut ws,
        14,
        false,
        [left_idle, hand_with_tip_at(center_room, BTN_TRIGGER)],
    );
    for _ in 0..20 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        if session.annotations().has_active_seg_stroke() {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(session.annotations().has_active_seg_stroke());

    vr.set_preferences(vr.preferences());
    let ret = vr.tick_with_ui(
        gpu,
        &mut session,
        &mut renderer,
        clock,
        |_ui, _sess, actions| {
            actions.return_to_desktop = true;
        },
    );
    assert!(ret.return_to_desktop_requested);
    assert!(!session.annotations().has_active_seg_stroke());

    send_pose(
        &mut ws,
        15,
        false,
        [left_idle, hand_with_tip_at(center_room, 0)],
    );
    for _ in 0..8 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        std::thread::sleep(Duration::from_millis(3));
    }
    send_pose(
        &mut ws,
        16,
        false,
        [left_idle, hand_with_tip_at(center_room, BTN_TRIGGER)],
    );
    for _ in 0..20 {
        clock += Duration::from_millis(16);
        vr.tick(gpu, &mut session, &mut renderer, clock);
        if session.annotations().has_active_seg_stroke() {
            break;
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(session.annotations().has_active_seg_stroke());
    vr.stop(Some(&mut session));
    assert!(!vr.is_active());
    assert!(!session.annotations().has_active_seg_stroke());
    assert_eq!(
        session
            .annotations_mut()
            .seg_mut()
            .unwrap()
            .pick_label_at(seg_ch.id, 0, [32, 32, 32])
            .unwrap(),
        0
    );
    session.close_clean();
}
