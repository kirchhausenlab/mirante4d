#[allow(dead_code)]
mod common;

use common::E2eApp;
use glam::{Quat, Vec3};
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_video_enc::LosslessEncoder;
use m4d_viewer::PanelKind;
use m4d_vr::compute_menu_quad_pose;
use m4d_vr::lan::protocol::{
    CODEC_ZSTD_RGBA8, ClientMessage, ControllerSample, EyePoseFrustum, PoseInputData,
    ServerMessage, decode_server_message, encode_client_message,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tungstenite::Message;

#[derive(Debug)]
struct AcceptSelfSigned;

impl ServerCertVerifier for AcceptSelfSigned {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::ED25519,
        ]
    }
}

fn tls_client_config() -> Arc<ClientConfig> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    Arc::new(
        ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AcceptSelfSigned))
            .with_no_client_auth(),
    )
}

fn http_get_tls(port: u16, path: &str, cfg: &Arc<ClientConfig>) -> Vec<u8> {
    let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let server_name = ServerName::try_from("localhost").unwrap();
    let conn = ClientConnection::new(Arc::clone(cfg), server_name).unwrap();
    let mut stream = StreamOwned::new(conn, tcp);
    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).unwrap();
    stream.flush().unwrap();
    let mut resp = Vec::new();
    let _ = stream.read_to_end(&mut resp);
    resp
}

fn parse_port_and_pin(app: &E2eApp) -> (u16, String) {
    let url = app
        .find_text_containing("https://")
        .expect("VR desktop UI must display https:// pairing URL")
        .0;
    let port: u16 = url
        .rsplit(':')
        .next()
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let pin_label = app
        .find_text_containing("PIN")
        .expect("VR desktop UI must display 6-digit PIN")
        .0;
    let pin = pin_label.split_whitespace().last().unwrap().to_string();
    assert_eq!(pin.len(), 6);
    (port, pin)
}

fn hands_aiming_at_menu(head_pos: [f32; 3]) -> [ControllerSample; 2] {
    let left_hand = ControllerSample {
        connected: true,
        grip_pos: [-0.25, 1.25, -0.45],
        grip_rot: [0.0, 0.0, 0.0, 1.0],
        aim_pos: [-0.25, 1.25, -0.45],
        aim_rot: [0.0, 0.0, 0.0, 1.0],
        ..ControllerSample::default()
    };
    let quad = compute_menu_quad_pose(&left_hand, Vec3::from_array(head_pos));
    let aim_origin = Vec3::new(0.25, 1.30, -0.10);
    let dir = (quad.pos - aim_origin).normalize();
    let rot = Quat::from_rotation_arc(Vec3::NEG_Z, dir);
    let right_hand = ControllerSample {
        connected: true,
        grip_pos: aim_origin.to_array(),
        grip_rot: rot.to_array(),
        aim_pos: aim_origin.to_array(),
        aim_rot: rot.to_array(),
        ..ControllerSample::default()
    };
    [left_hand, right_hand]
}

#[test]
fn app_vr_enter_tls_wss_pairing_stereo_stream_in_headset_menu_and_return_to_desktop() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());

    let mut app = E2eApp::new(1280, 800);
    app.open_package(&pkg);
    app.click_accessible("Add annotation channel");
    app.click_exact_text("Add segmentation channel");
    app.settle(5);
    app.app.session_mut().unwrap().annotations_mut().brush_3d = false;

    app.click_exact_text("Enter VR");
    assert!(app.app.is_vr_active());
    app.step();
    app.step();

    assert!(
        app.find_exact_text("VR Session").is_some(),
        "missing VR Session in: {}",
        app.all_text_joined()
    );
    assert!(
        app.find_exact_text("Return to desktop").is_some(),
        "missing Return to desktop in: {}",
        app.all_text_joined()
    );
    app.click_exact_text("Lossless");
    app.click_exact_text("768");
    app.step();

    let (port, pin) = parse_port_and_pin(&app);
    let cfg = tls_client_config();

    let html = http_get_tls(port, "/", &cfg);
    let html_str = String::from_utf8_lossy(&html);
    assert!(html_str.starts_with("HTTP/1.1 200 OK") && html_str.contains("Mirante4D VR"));
    assert!(
        http_get_tls(port, "/zstd.wasm", &cfg)
            .windows(4)
            .any(|w| w == b"\0asm")
    );
    assert!(
        http_get_tls(port, "/controllers.bin", &cfg)
            .windows(4)
            .any(|w| w == b"M4CM")
    );

    let connect_ws = |port: u16| {
        let tcp = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let _ = tcp.set_read_timeout(Some(Duration::from_secs(3)));
        let server_name = ServerName::try_from("localhost").unwrap();
        let conn = ClientConnection::new(Arc::clone(&cfg), server_name).unwrap();
        let tls = StreamOwned::new(conn, tcp);
        tungstenite::client(format!("wss://localhost:{port}/ws"), tls)
            .unwrap()
            .0
    };

    let mut bad_ws = connect_ws(port);
    bad_ws
        .send(Message::Binary(
            encode_client_message(&ClientMessage::PairRequest {
                pin: *b"000000",
                supports_h264: true,
                supports_hevc: false,
                supports_ar: true,
            })
            .into(),
        ))
        .unwrap();
    let bad_reply = match bad_ws.read().unwrap() {
        Message::Binary(b) => decode_server_message(&b).unwrap(),
        other => panic!("expected binary pair response, got {other:?}"),
    };
    assert!(matches!(
        bad_reply,
        ServerMessage::PairResponse {
            accepted: false,
            ..
        }
    ));

    let mut ws = connect_ws(port);
    let mut pin_bytes = [0u8; 6];
    pin_bytes.copy_from_slice(pin.as_bytes());
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::PairRequest {
            pin: pin_bytes,
            supports_h264: true,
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
            other => panic!("expected accepted PairResponse, got {other:?}"),
        },
        other => panic!("expected binary pair response, got {other:?}"),
    };
    assert!(gen_id >= 1);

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

    for _ in 0..40 {
        app.app.tick_vr(app.gpu, Instant::now());
        std::thread::sleep(Duration::from_millis(5));
        app.step();
        if app.find_text_containing("Active").is_some() {
            break;
        }
    }
    assert!(app.find_text_containing("Active").is_some());

    let mut got_menu = false;
    let mut overlay_pkt = None;
    let mut stereo_pkt = None;
    for _ in 0..12 {
        let msg = match ws.read().unwrap() {
            Message::Binary(b) => decode_server_message(&b).unwrap(),
            other => panic!("expected binary server message, got {other:?}"),
        };
        match msg {
            ServerMessage::MenuTexture {
                width,
                height,
                zstd_rgba8,
                ..
            } => {
                assert_eq!((width, height), (1024, 1280));
                let menu_rgba = LosslessEncoder::decompress_bytes(&zstd_rgba8).unwrap();
                assert_eq!(menu_rgba.len(), 1024 * 1280 * 4);
                let lit_menu = menu_rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[0] > 20 || p[1] > 20 || p[2] > 20)
                    .count();
                assert!(
                    lit_menu > 50_000,
                    "rendered in-headset menu texture must be non-blank, got {lit_menu} lit px"
                );
                got_menu = true;
            }
            ServerMessage::SceneOverlay(ov) => {
                overlay_pkt = Some(ov);
            }
            ServerMessage::StereoFrame(p) => {
                stereo_pkt = Some(p);
                break;
            }
            _ => {}
        }
    }
    assert!(got_menu);
    let ov = overlay_pkt.expect("expected SceneOverlay");
    assert!(
        ov.menu_visible && ov.laser_active && ov.laser_hit_valid,
        "aiming right hand at left-hand VR menu must report menu_visible + laser_hit_valid: {ov:?}"
    );
    let pkt = stereo_pkt.expect("expected StereoFrame");
    assert_eq!((pkt.generation, pkt.codec), (gen_id, CODEC_ZSTD_RGBA8));
    assert_eq!((pkt.eye_width, pkt.eye_height), (768, 768));
    let raw = LosslessEncoder::decompress_bytes(&pkt.video_payload).unwrap();
    assert_eq!(raw.len(), 768 * 2 * 768 * 4);
    let lit_stereo = raw
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| p[0] > 25 || p[1] > 25 || p[2] > 25)
        .count();
    assert!(
        lit_stereo > 1000,
        "streamed stereo volume frame must contain non-blank rendered pixels, got {lit_stereo}"
    );

    let mut intruder_ws = connect_ws(port);
    intruder_ws
        .send(Message::Binary(
            encode_client_message(&ClientMessage::PairRequest {
                pin: *b"999999",
                supports_h264: true,
                supports_hevc: false,
                supports_ar: false,
            })
            .into(),
        ))
        .unwrap();
    let intruder_reply = match intruder_ws.read().unwrap() {
        Message::Binary(b) => decode_server_message(&b).unwrap(),
        other => panic!("expected binary pair response, got {other:?}"),
    };
    assert!(matches!(
        intruder_reply,
        ServerMessage::PairResponse {
            accepted: false,
            ..
        }
    ));
    drop(intruder_ws);

    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::FrameAck {
            generation: gen_id,
            frame_seq: pkt.frame_seq,
            shown_timepoint: pkt.timepoint,
            shown_placement_seq: pkt.placement_seq,
            menu_seq: 1,
        })
        .into(),
    ))
    .unwrap();
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::PoseInput(Box::new(PoseInputData {
            generation: gen_id,
            pose_seq: 2,
            timestamp_us: 16_000,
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
    app.click_exact_text("1024");
    app.step();
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::RequestIdr {
            generation: gen_id,
            reason: 1,
        })
        .into(),
    ))
    .unwrap();

    let _ = ws
        .get_mut()
        .sock
        .set_read_timeout(Some(Duration::from_millis(25)));
    let mut resized_pkt = None;
    for _ in 0..40 {
        app.app.tick_vr(app.gpu, Instant::now());
        loop {
            match ws.read() {
                Ok(Message::Binary(bytes)) => {
                    if let Ok(ServerMessage::StereoFrame(p)) = decode_server_message(&bytes)
                        && p.eye_width == 1024
                    {
                        resized_pkt = Some(p);
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
        if resized_pkt.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let resized_pkt = resized_pkt.expect("expected resized 1024x1024 StereoFrame");
    assert_eq!(resized_pkt.eye_height, 1024);

    app.click_exact_text("Return to desktop");
    app.settle(10);
    assert!(!app.app.is_vr_active());
    assert!(app.app.session().is_some());
    assert!(!app.app.session().unwrap().annotations().brush_3d);
    let (_, _, xy_px) = app.read_panel_rgba8(PanelKind::Xy);
    assert!(
        xy_px
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[0] > 40 || p[1] > 40 || p[2] > 40)
    );
}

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
