use crate::common::E2eApp;
use crate::{parse_port_and_pin, tls_client_config};
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_vr::lan::protocol::{
    ClientMessage, ControllerSample, EyePoseFrustum, PoseInputData, ServerMessage,
    decode_server_message, encode_client_message,
};
use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tungstenite::Message;

#[test]
fn lan_vr_duplicate_pair_takeover_generation_isolation_and_ctrl_disconnect_flush() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&pkg);
    app.click_exact_text("Enter VR");
    app.settle(3);
    assert!(app.app.is_vr_active());

    let (port, pin) = parse_port_and_pin(&app);
    let pin_bytes: [u8; 6] = pin.as_bytes().try_into().unwrap();
    let tls_cfg = tls_client_config();

    let connect_ws = || {
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let conn = ClientConnection::new(
            Arc::clone(&tls_cfg),
            ServerName::try_from("localhost").unwrap(),
        )
        .unwrap();
        let tls = StreamOwned::new(conn, tcp);
        let (ws, _) =
            tungstenite::client(format!("wss://127.0.0.1:{port}/ws"), tls).expect("ws connect");
        ws
    };

    let mut ws1 = connect_ws();
    let pair_bytes = encode_client_message(&ClientMessage::PairRequest {
        pin: pin_bytes,
        supports_h264: false,
        supports_hevc: false,
        supports_ar: true,
    });
    ws1.send(Message::Binary(pair_bytes.clone().into()))
        .unwrap();
    let gen1 = match ws1.read().unwrap() {
        Message::Binary(b) => match decode_server_message(&b).unwrap() {
            ServerMessage::PairResponse {
                accepted: true,
                generation,
                ..
            } => generation,
            other => panic!("unexpected pair1 resp: {other:?}"),
        },
        other => panic!("unexpected ws1 msg: {other:?}"),
    };
    assert_eq!(gen1, 1);

    ws1.send(Message::Binary(pair_bytes.clone().into()))
        .unwrap();
    match ws1.read().unwrap() {
        Message::Binary(b) => match decode_server_message(&b).unwrap() {
            ServerMessage::PairResponse {
                accepted: true,
                generation,
                ..
            } => assert_eq!(generation, gen1),
            other => panic!("duplicate pair must keep same generation: {other:?}"),
        },
        other => panic!("unexpected dup pair msg: {other:?}"),
    }
    app.app.tick_vr(app.gpu, Instant::now());

    let mut ws2 = connect_ws();
    ws2.send(Message::Binary(pair_bytes.into())).unwrap();
    let gen2 = match ws2.read().unwrap() {
        Message::Binary(b) => match decode_server_message(&b).unwrap() {
            ServerMessage::PairResponse {
                accepted: true,
                generation,
                ..
            } => generation,
            other => panic!("unexpected pair2 resp: {other:?}"),
        },
        other => panic!("unexpected ws2 msg: {other:?}"),
    };
    assert_eq!(gen2, 2);

    let _ = ws1
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(200)));
    for _ in 0..10 {
        match ws1.read() {
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    drop(ws1);

    std::thread::sleep(Duration::from_millis(25));
    app.app.tick_vr(app.gpu, Instant::now());

    ws2.send(Message::Binary(
        encode_client_message(&ClientMessage::SessionEvent {
            generation: gen1,
            kind: 5,
        })
        .into(),
    ))
    .unwrap();
    ws2.send(Message::Binary(
        encode_client_message(&ClientMessage::PoseInput(Box::new(PoseInputData {
            generation: gen1,
            pose_seq: 99,
            timestamp_us: 99_000,
            mode_ar: true,
            head_pos: [9.0, 9.0, 9.0],
            head_rot: [0.0, 0.0, 0.0, 1.0],
            eyes: [EyePoseFrustum::default(); 2],
            hands: [ControllerSample::default(); 2],
            reference_reset_seq: 0,
        })))
        .into(),
    ))
    .unwrap();

    ws2.send(Message::Binary(
        encode_client_message(&ClientMessage::SessionEvent {
            generation: gen2,
            kind: 1,
        })
        .into(),
    ))
    .unwrap();
    ws2.send(Message::Binary(
        encode_client_message(&ClientMessage::PoseInput(Box::new(PoseInputData {
            generation: gen2,
            pose_seq: 1,
            timestamp_us: 10_000,
            mode_ar: false,
            head_pos: [0.0, 1.6, 0.0],
            head_rot: [0.0, 0.0, 0.0, 1.0],
            eyes: [EyePoseFrustum::default(); 2],
            hands: [ControllerSample::default(); 2],
            reference_reset_seq: 0,
        })))
        .into(),
    ))
    .unwrap();

    let _ = ws2
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(30)));
    let mut got_gen2_frame = false;
    for _ in 0..40 {
        app.app.tick_vr(app.gpu, Instant::now());
        loop {
            match ws2.read() {
                Ok(Message::Binary(b)) => {
                    if let Ok(ServerMessage::StereoFrame(sf)) = decode_server_message(&b) {
                        assert_eq!(sf.generation, gen2);
                        got_gen2_frame = true;
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        if got_gen2_frame {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        got_gen2_frame,
        "client 2 must continue receiving stereo frames after client 1 takeover/disconnect"
    );

    app.click_exact_text("Return to desktop");
    app.step();
    assert!(!app.app.is_vr_active());

    let _ = ws2
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(250)));
    let mut saw_ctrl_disconnect = false;
    for _ in 0..20 {
        match ws2.read() {
            Ok(Message::Binary(b)) => {
                if let Ok(ServerMessage::ControlCommand { generation, kind }) =
                    decode_server_message(&b)
                    && generation == gen2
                    && kind == m4d_vr::lan::protocol::CTRL_DISCONNECT
                {
                    saw_ctrl_disconnect = true;
                    break;
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    assert!(
        saw_ctrl_disconnect,
        "VrController::stop must flush CTRL_DISCONNECT to the headset before closing"
    );

    app.click_exact_text("Enter VR");
    app.settle(3);
    assert!(app.app.is_vr_active());
    let (port2, pin2) = parse_port_and_pin(&app);
    let pin2_bytes: [u8; 6] = pin2.as_bytes().try_into().unwrap();
    let tcp = TcpStream::connect(("127.0.0.1", port2)).unwrap();
    let conn = ClientConnection::new(
        Arc::clone(&tls_cfg),
        ServerName::try_from("localhost").unwrap(),
    )
    .unwrap();
    let (mut ws3, _) = tungstenite::client(
        format!("wss://127.0.0.1:{port2}/ws"),
        StreamOwned::new(conn, tcp),
    )
    .expect("ws3 connect");
    ws3.send(Message::Binary(
        encode_client_message(&ClientMessage::PairRequest {
            pin: pin2_bytes,
            supports_h264: false,
            supports_hevc: false,
            supports_ar: false,
        })
        .into(),
    ))
    .unwrap();
    let gen3 = match ws3.read().unwrap() {
        Message::Binary(b) => match decode_server_message(&b).unwrap() {
            ServerMessage::PairResponse {
                accepted: true,
                generation,
                ..
            } => generation,
            other => panic!("unexpected pair3 resp: {other:?}"),
        },
        other => panic!("unexpected ws3 msg: {other:?}"),
    };
    app.click_exact_text("Return to desktop");
    app.step();
    assert!(!app.app.is_vr_active());
    let _ = ws3
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(250)));
    let mut saw_pre_poll_disconnect = false;
    for _ in 0..20 {
        match ws3.read() {
            Ok(Message::Binary(b)) => {
                if let Ok(ServerMessage::ControlCommand { generation, kind }) =
                    decode_server_message(&b)
                    && generation == gen3
                    && kind == m4d_vr::lan::protocol::CTRL_DISCONNECT
                {
                    saw_pre_poll_disconnect = true;
                    break;
                }
            }
            Ok(Message::Close(_)) | Err(_) => break,
            Ok(_) => {}
        }
    }
    assert!(
        saw_pre_poll_disconnect,
        "pre-poll VrController::stop must still flush CTRL_DISCONNECT to active headset"
    );
}

#[test]
fn lan_vr_rejects_oversized_ws_frame_and_overlay_burst_does_not_starve_stereo() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut app = E2eApp::new(1280, 800);
    app.open_package(&pkg);
    app.click_exact_text("Enter VR");
    app.settle(3);
    assert!(app.app.is_vr_active());

    let (port, pin) = parse_port_and_pin(&app);
    let pin_bytes: [u8; 6] = pin.as_bytes().try_into().unwrap();
    let tls_cfg = tls_client_config();
    let connect_ws = || {
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let conn = ClientConnection::new(
            Arc::clone(&tls_cfg),
            ServerName::try_from("localhost").unwrap(),
        )
        .unwrap();
        tungstenite::client(
            format!("wss://127.0.0.1:{port}/ws"),
            StreamOwned::new(conn, tcp),
        )
        .expect("ws connect")
        .0
    };

    let mut ws = connect_ws();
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
            other => panic!("unexpected pair resp: {other:?}"),
        },
        other => panic!("unexpected ws msg: {other:?}"),
    };

    let mut bad_ws = connect_ws();
    let _ = bad_ws
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(500)));
    let _ = bad_ws.send(Message::Binary(vec![0u8; 5000].into()));
    let rejected = matches!(bad_ws.read(), Err(_) | Ok(Message::Close(_)));
    assert!(rejected, "WS frame > 4096 bytes must be rejected");
    drop(bad_ws);

    for _ in 0..64 {
        ws.send(Message::Binary(
            encode_client_message(&ClientMessage::SessionEvent {
                generation: gen_id,
                kind: 250,
            })
            .into(),
        ))
        .unwrap();
    }
    let mut ws2 = connect_ws();
    ws2.send(Message::Binary(
        encode_client_message(&ClientMessage::PairRequest {
            pin: pin_bytes,
            supports_h264: false,
            supports_hevc: false,
            supports_ar: false,
        })
        .into(),
    ))
    .unwrap();
    let gen2 = match ws2.read().unwrap() {
        Message::Binary(b) => match decode_server_message(&b).unwrap() {
            ServerMessage::PairResponse {
                accepted: true,
                generation,
                ..
            } => generation,
            other => panic!("unexpected takeover resp: {other:?}"),
        },
        other => panic!("unexpected ws2 msg: {other:?}"),
    };
    ws2.send(Message::Binary(
        encode_client_message(&ClientMessage::SessionEvent {
            generation: gen2,
            kind: 1,
        })
        .into(),
    ))
    .unwrap();
    ws2.send(Message::Binary(
        encode_client_message(&ClientMessage::PoseInput(Box::new(PoseInputData {
            generation: gen2,
            pose_seq: 1,
            timestamp_us: 10_000,
            mode_ar: false,
            head_pos: [0.0, 1.6, 0.0],
            head_rot: [0.0, 0.0, 0.0, 1.0],
            eyes: [EyePoseFrustum::default(); 2],
            hands: [ControllerSample::default(); 2],
            reference_reset_seq: 0,
        })))
        .into(),
    ))
    .unwrap();

    let _ = ws2
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(30)));
    let mut got_stereo = false;
    let mut overlay_count = 0usize;
    for _ in 0..50 {
        app.app.tick_vr(app.gpu, Instant::now());
        loop {
            match ws2.read() {
                Ok(Message::Binary(b)) => match decode_server_message(&b) {
                    Ok(ServerMessage::StereoFrame(_)) => got_stereo = true,
                    Ok(ServerMessage::SceneOverlay(_)) => overlay_count += 1,
                    _ => {}
                },
                Ok(_) => {}
                Err(_) => break,
            }
        }
        if got_stereo {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        got_stereo,
        "burst ticks must still deliver StereoFrame without overlay starvation (overlays={overlay_count})"
    );
    assert!(
        overlay_count < 25,
        "latest-wins overlay slot must coalesce bursts instead of flooding out_tx (got {overlay_count})"
    );
    drop(ws);
    app.click_exact_text("Return to desktop");
}
