use crate::common::E2eApp;
use crate::{hands_aiming_at_menu, http_get_tls, parse_port_and_pin, tls_client_config};
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_video_enc::LosslessEncoder;
use m4d_viewer::PanelKind;
use m4d_vr::lan::protocol::{
    CODEC_ZSTD_RGBA8, ClientMessage, ControllerSample, EyePoseFrustum, PoseInputData,
    ServerMessage, decode_server_message, encode_client_message,
};
use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tungstenite::Message;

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
    assert!(
        app.find_exact_text("Bitrate").is_some(),
        "VR desktop screen must expose Bitrate control"
    );
    assert!(
        app.find_exact_text("75% scale while moving").is_some(),
        "VR desktop screen must expose VR interactive motion scale control"
    );
    app.click_exact_text("Lossless");
    app.click_exact_text("768");
    app.click_exact_text("75% scale while moving");
    app.step();
    let persisted = m4d_app::AppConfig::load_from(
        app.app
            .config
            .config_file_path()
            .expect("isolated config path")
            .to_path_buf(),
    );
    assert_eq!(
        persisted.vr_prefs.compression,
        m4d_vr::VrCompression::LosslessZstd
    );
    assert_eq!(persisted.vr_prefs.eye_size, 768);
    assert!(!persisted.vr_prefs.interactive_scale);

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

    let backoff_start = Instant::now();
    let mut throttled_ws = connect_ws(port);
    throttled_ws
        .send(Message::Binary(
            encode_client_message(&ClientMessage::PairRequest {
                pin: *b"000001",
                supports_h264: true,
                supports_hevc: false,
                supports_ar: true,
            })
            .into(),
        ))
        .unwrap();
    let throttled_reply = match throttled_ws.read().unwrap() {
        Message::Binary(b) => decode_server_message(&b).unwrap(),
        other => panic!("expected binary throttled response, got {other:?}"),
    };
    assert!(matches!(
        throttled_reply,
        ServerMessage::PairResponse {
            accepted: false,
            ..
        }
    ));
    assert!(
        backoff_start.elapsed() < Duration::from_millis(350),
        "per-IP backoff rejection must not sleep worker thread"
    );
    drop(throttled_ws);
    std::thread::sleep(Duration::from_millis(1050));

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

    app.click_exact_text("Help");
    app.click_exact_text("Controls");
    app.click_exact_text("Virtual Reality");
    app.step();
    let controls_txt = app.all_text_joined();
    assert!(
        controls_txt.contains("Both Triggers"),
        "Controls modal VR tab must list Both Triggers: {controls_txt}"
    );
    assert!(
        !controls_txt.contains("Move and turn"),
        "Controls modal VR tab must not contain stale Move and turn copy: {controls_txt}"
    );
}
