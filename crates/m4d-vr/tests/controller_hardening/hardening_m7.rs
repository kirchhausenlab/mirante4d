use crate::{AcceptAnyCert, shared_gpu};
use glam::{DQuat, DVec3};
use m4d_render::VolumeRenderer;
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_viewer::{MemoryBudgets, ViewerSession};
use m4d_vr::lan::protocol::{
    ClientMessage, ServerMessage, decode_server_message, encode_client_message,
};
use m4d_vr::{
    BTN_TRIGGER, ControllerSample, DatasetRig, EyePoseFrustum, IDR_REASON_CODEC_FALLBACK,
    KeyboardLayout, PoseInputData, VR_MENU_HEIGHT, VR_MENU_WIDTH, VrCompression, VrController,
    VrMenuSurface, VrPreferences, VrSessionState,
};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tungstenite::Message;

fn make_hand(pos: DVec3, rot: DQuat, buttons: u16) -> ControllerSample {
    ControllerSample {
        connected: true,
        grip_pos: [pos.x as f32, pos.y as f32, pos.z as f32],
        grip_rot: [rot.x as f32, rot.y as f32, rot.z as f32, rot.w as f32],
        aim_pos: [pos.x as f32, pos.y as f32, pos.z as f32],
        aim_rot: [rot.x as f32, rot.y as f32, rot.z as f32, rot.w as f32],
        trigger: if (buttons & BTN_TRIGGER) != 0 {
            1.0
        } else {
            0.0
        },
        grip: 0.0,
        thumbstick: [0.0, 0.0],
        buttons,
    }
}

#[test]
fn two_hand_grab_360_swing_gimbal_pass_crossover_and_dual_hand_twist() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut rig = DatasetRig::new(session.manifest());
    let head_pos = DVec3::new(0.0, 1.6, 0.0);
    let head_rot = DQuat::IDENTITY;
    let idle = [ControllerSample::default(); 2];
    rig.update(head_pos, head_rot, &idle, 0, true);

    let radius = 0.25;
    let mid = DVec3::new(0.0, 1.35, -0.45);
    let hand_pair = |theta: f64, l_rot: DQuat, r_rot: DQuat| {
        let dir_v = DVec3::new(theta.cos(), 0.0, theta.sin()) * radius;
        [
            make_hand(mid - dir_v, l_rot, BTN_TRIGGER),
            make_hand(mid + dir_v, r_rot, BTN_TRIGGER),
        ]
    };

    let start_rot = rig.pose().rotation;
    let start_hands = hand_pair(0.0, DQuat::IDENTITY, DQuat::IDENTITY);
    let anchor_ds = rig.room_to_dataset(
        (m4d_vr::grip_contact_point(&start_hands[0]) + m4d_vr::grip_contact_point(&start_hands[1]))
            * 0.5,
    );
    rig.update(head_pos, head_rot, &start_hands, 0, true);

    let mut prev_fwd = rig.pose().rotation * DVec3::Z;
    let mut prev_up = rig.pose().rotation * DVec3::Y;
    for step in 1..=72 {
        let theta = (step as f64) * 5f64.to_radians();
        let swing_q = DQuat::from_rotation_y(-theta);
        let hands = hand_pair(theta, swing_q, swing_q);
        rig.update(head_pos, head_rot, &hands, 0, true);
        let cur_fwd = rig.pose().rotation * DVec3::Z;
        let cur_up = rig.pose().rotation * DVec3::Y;
        assert!(prev_fwd.dot(cur_fwd) > 0.98, "swing flipped at step {step}");
        assert!(prev_up.dot(cur_up) > 0.98, "up flipped at step {step}");
        prev_fwd = cur_fwd;
        prev_up = cur_up;
        let cur_mid =
            (m4d_vr::grip_contact_point(&hands[0]) + m4d_vr::grip_contact_point(&hands[1])) * 0.5;
        assert!((rig.room_to_dataset(cur_mid) - anchor_ds).length() < 1e-3);
    }
    assert!(rig.pose().rotation.dot(start_rot).abs() > 0.999);

    let cross_close = [
        make_hand(
            mid + DVec3::new(-0.02, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
        make_hand(
            mid + DVec3::new(0.02, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
    ];
    let before_cross = rig.pose().rotation;
    assert!(!rig.update(head_pos, head_rot, &cross_close, 0, true));
    let crossed = [
        make_hand(
            mid + DVec3::new(0.25, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
        make_hand(
            mid + DVec3::new(-0.25, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
    ];
    assert!(!rig.update(head_pos, head_rot, &crossed, 0, true));
    assert!(rig.pose().rotation.dot(before_cross).abs() > 0.9999);
    let after_cross = [
        make_hand(
            mid + DVec3::new(0.26, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
        make_hand(
            mid + DVec3::new(-0.26, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
    ];
    assert!(rig.update(head_pos, head_rot, &after_cross, 0, true));
    assert!(rig.pose().rotation.dot(before_cross).abs() > 0.999);

    rig.update(head_pos, head_rot, &idle, 0, true);
    let r_gimbal_start = DQuat::from_rotation_z(-70f64.to_radians());
    let g_start = [
        make_hand(
            mid + DVec3::new(-radius, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
        make_hand(
            mid + DVec3::new(radius, 0.0, 0.0),
            r_gimbal_start,
            BTN_TRIGGER,
        ),
    ];
    rig.update(head_pos, head_rot, &g_start, 0, true);
    let mut prev_up = rig.pose().rotation * DVec3::Y;
    for deg in (-115..=-75).rev().step_by(5) {
        let r_rot = DQuat::from_rotation_z((deg as f64).to_radians());
        let h = [
            make_hand(
                mid + DVec3::new(-radius, 0.0, 0.0),
                DQuat::IDENTITY,
                BTN_TRIGGER,
            ),
            make_hand(mid + DVec3::new(radius, 0.0, 0.0), r_rot, BTN_TRIGGER),
        ];
        rig.update(head_pos, head_rot, &h, 0, true);
        let cur_up = rig.pose().rotation * DVec3::Y;
        assert!(prev_up.dot(cur_up) > 0.98, "gimbal snap at {deg} deg");
        prev_up = cur_up;
    }

    rig.update(head_pos, head_rot, &idle, 0, true);
    let base_pose = rig.pose();
    let tw_start = [
        make_hand(
            mid + DVec3::new(-radius, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
        make_hand(
            mid + DVec3::new(radius, 0.0, 0.0),
            DQuat::IDENTITY,
            BTN_TRIGGER,
        ),
    ];
    rig.update(head_pos, head_rot, &tw_start, 0, true);
    for step in 1..=9 {
        let roll = DQuat::from_rotation_x((step as f64) * 10f64.to_radians());
        let h = [
            make_hand(mid + DVec3::new(-radius, 0.0, 0.0), roll, BTN_TRIGGER),
            make_hand(mid + DVec3::new(radius, 0.0, 0.0), roll, BTN_TRIGGER),
        ];
        rig.update(head_pos, head_rot, &h, 0, true);
    }
    let expected_rot =
        (DQuat::from_rotation_x(90f64.to_radians()) * base_pose.rotation).normalize();
    assert!(rig.pose().rotation.dot(expected_rot).abs() > 0.999);
    session.close_clean();
}

#[test]
fn virtual_keyboard_bottom_docked_stays_inside_menu_bounds_with_tall_body() {
    let gpu = shared_gpu();
    let mut menu = VrMenuSurface::new(gpu).unwrap();
    let right_hand = ControllerSample::default();
    let mut text = String::from("42");
    let mut field_id = egui::Id::NULL;
    let logical_h = (VR_MENU_HEIGHT as f32) / 2.0;

    let closed_png = menu
        .step_and_render(gpu, None, &right_hand, |ui| {
            ui.allocate_space(egui::vec2(200.0, 560.0));
            field_id = ui.text_edit_singleline(&mut text).id;
        })
        .unwrap()
        .unwrap();
    let closed_rgba = m4d_video_enc::LosslessEncoder::decompress_bytes(&closed_png).unwrap();

    for (layout, expected_labels) in [
        (
            KeyboardLayout::Numeric,
            &["0", "00", "Clear", "Apply", "Cancel"][..],
        ),
        (
            KeyboardLayout::Qwerty,
            &["Space", "Shift", "Bksp", "Apply", "Cancel"][..],
        ),
    ] {
        menu.keyboard_mut().open_for(field_id, layout);
        menu.mark_dirty();
        let open_png = menu
            .step_and_render(gpu, None, &right_hand, |ui| {
                ui.allocate_space(egui::vec2(200.0, 560.0));
                ui.text_edit_singleline(&mut text);
            })
            .unwrap()
            .unwrap();
        let open_rgba = m4d_video_enc::LosslessEncoder::decompress_bytes(&open_png).unwrap();
        let row_bytes = (VR_MENU_WIDTH as usize) * 4;
        let bottom_start = (VR_MENU_HEIGHT as usize - 100) * row_bytes;
        assert_ne!(
            &open_rgba[bottom_start..],
            &closed_rgba[bottom_start..],
            "bottom rows of rendered VrMenuSurface texture must draw {layout:?} keyboard"
        );

        let ctx_probe = menu.context().clone();
        let mut out = ctx_probe.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2((VR_MENU_WIDTH as f32) / 2.0, logical_h),
                )),
                ..Default::default()
            },
            |ui| {
                egui::Panel::bottom("vr-virtual-keyboard")
                    .default_size(232.0)
                    .show_separator_line(false)
                    .show(ui, |ui| {
                        menu.keyboard_mut().show(ui);
                    });
                ui.scope_builder(
                    egui::UiBuilder::new().scope_id(egui::Id::unique("vr-menu-body")),
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            ui.allocate_space(egui::vec2(200.0, 560.0));
                            ui.text_edit_singleline(&mut text);
                        });
                    },
                );
            },
        );
        out.textures_delta.clear();
        for &lbl in expected_labels {
            let rect = out
                .shapes
                .iter()
                .find_map(|cs| match &cs.shape {
                    egui::epaint::Shape::Text(t) if t.galley.text() == lbl => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing key {lbl} in {layout:?}"));
            assert!(
                rect.max.y <= logical_h + 0.5,
                "key {lbl} clipped in {layout:?}: max.y={} > {logical_h}",
                rect.max.y
            );
        }
    }
}

#[test]
fn lan_host_enforces_supports_ar_suspended_mode_sync_and_codec_fallback() {
    let dir = tempdir().unwrap();
    let pkg = build_vr_2t_pkg(dir.path());
    let gpu = shared_gpu();
    let mut session = ViewerSession::open(&pkg, MemoryBudgets::auto_detect()).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, 64 * 1024 * 1024).unwrap();
    let mut vr = VrController::new(VrPreferences {
        compression: VrCompression::AutoHardware,
        passthrough: true,
        eye_size: 512,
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

    let pin_bytes: [u8; 6] = pairing.pin.as_bytes().try_into().unwrap();
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::PairRequest {
            pin: pin_bytes,
            supports_h264: true,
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
        other => panic!("unexpected msg: {other:?}"),
    };

    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::SessionEvent {
            generation: gen_id,
            kind: 2,
        })
        .into(),
    ))
    .unwrap();
    let mut bad_pose = PoseInputData {
        generation: gen_id,
        pose_seq: 1,
        timestamp_us: 1000,
        mode_ar: true,
        head_pos: [0.0, 1.5, 0.0],
        head_rot: [0.0, 0.0, 0.0, 1.0],
        eyes: [EyePoseFrustum::default(); 2],
        hands: [ControllerSample::default(); 2],
        reference_reset_seq: 0,
    };
    bad_pose.hands[0].trigger = f32::NAN;
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::PoseInput(Box::new(bad_pose))).into(),
    ))
    .unwrap();
    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::RequestIdr {
            generation: gen_id,
            reason: IDR_REASON_CODEC_FALLBACK,
        })
        .into(),
    ))
    .unwrap();

    let now = Instant::now();
    for _ in 0..20 {
        vr.tick_with_ui(gpu, &mut session, &mut renderer, now, |_u, _s, acts| {
            assert!(!acts.supports_ar);
        });
        if vr.status().state == VrSessionState::Active {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!vr.status().supports_ar);
    assert!(!vr.status().passthrough_active);
    assert!(!vr.preferences().passthrough);
    assert!(vr.rig().is_none());
    let mut try_ar = vr.preferences();
    try_ar.passthrough = true;
    vr.set_preferences(try_ar);
    assert!(!vr.preferences().passthrough);
    assert_eq!(
        vr.status().encoder_backend,
        m4d_video_enc::EncoderBackendKind::LosslessZstd
    );

    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::SessionEvent {
            generation: gen_id,
            kind: 3,
        })
        .into(),
    ))
    .unwrap();
    for _ in 0..20 {
        vr.tick(gpu, &mut session, &mut renderer, now);
        if vr.status().state == VrSessionState::Suspended {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(vr.status().state, VrSessionState::Suspended);

    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::SessionEvent {
            generation: gen_id,
            kind: 1,
        })
        .into(),
    ))
    .unwrap();
    for _ in 0..10 {
        vr.tick(gpu, &mut session, &mut renderer, now);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        vr.status().state,
        VrSessionState::Suspended,
        "SessionEvent(1) while hidden must not leave Suspended"
    );

    ws.send(Message::Binary(
        encode_client_message(&ClientMessage::RequestIdr {
            generation: gen_id,
            reason: IDR_REASON_CODEC_FALLBACK,
        })
        .into(),
    ))
    .unwrap();
    for _ in 0..8 {
        vr.tick(gpu, &mut session, &mut renderer, now);
        std::thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(vr.status().state, VrSessionState::Suspended);
    assert!(!vr.recover_from_fault());

    vr.stop(Some(&mut session));
    session.close_clean();
}
