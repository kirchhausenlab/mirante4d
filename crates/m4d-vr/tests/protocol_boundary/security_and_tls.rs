use m4d_vr::lan::protocol::{
    ControllerSample, EyePoseFrustum, IDR_REASON_CODEC_FALLBACK, IDR_REASON_DECODE_ERROR,
    PoseInputData, ProtocolError, decode_client_message, encode_client_message,
};
use m4d_vr::lan::security::{
    InboundQueue, LanEvent, MAX_PENDING_SESSION_EVENTS, MAX_PRE_AUTH_CONNS, MAX_PRE_AUTH_PER_IP,
    MAX_TRACKED_THROTTLE_IPS, MAX_UNAUTH_WS_CONNS, MAX_UNAUTH_WS_PER_IP, PIN_BASE_BACKOFF,
    PIN_MAX_BACKOFF, PinThrottle, new_pre_auth_limiter, new_unauth_ws_limiter,
};
use m4d_vr::lan::server::{LanServer, format_pairing_url};
use m4d_vr::lan::tls::{collect_lan_ips, is_stable_san_ip};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

fn valid_pose(gen_id: u32, seq: u32) -> PoseInputData {
    PoseInputData {
        generation: gen_id,
        pose_seq: seq,
        timestamp_us: u64::from(seq) * 1000,
        mode_ar: false,
        head_pos: [0.0, 1.5, 0.0],
        head_rot: [0.0, 0.0, 0.0, 1.0],
        eyes: [EyePoseFrustum::default(); 2],
        hands: [ControllerSample::default(); 2],
        reference_reset_seq: 0,
    }
}

#[test]
fn pose_input_validation_rejects_nan_zero_quat_and_inverted_frustum() {
    let base = valid_pose(1, 1);
    assert!(base.is_valid());
    let encoded = encode_client_message(&m4d_vr::ClientMessage::PoseInput(Box::new(base.clone())));
    assert!(decode_client_message(&encoded).is_ok());

    let mut cases = Vec::new();
    let mut p = base.clone();
    p.head_rot = [0.0, 0.0, 0.0, 0.0];
    cases.push(("zero_head_rot", p));

    let mut p = base.clone();
    p.eyes[0].rot = [0.0, 0.0, 0.0, 0.0];
    cases.push(("zero_eye_rot", p));

    let mut p = base.clone();
    p.eyes[1].pos[0] = f32::NAN;
    cases.push(("nan_eye_pos", p));

    let mut p = base.clone();
    p.eyes[0].tan_left = 0.5;
    p.eyes[0].tan_right = -0.5;
    cases.push(("inverted_frustum_x", p));

    let mut p = base.clone();
    p.eyes[1].tan_bottom = 0.2;
    p.eyes[1].tan_top = 0.2;
    cases.push(("degenerate_frustum_y", p));

    let mut p = base.clone();
    p.hands[0].grip_pos[2] = f32::INFINITY;
    cases.push(("inf_hand_pos", p));

    let mut p = base.clone();
    p.hands[1].aim_rot[1] = f32::NAN;
    cases.push(("nan_aim_rot", p));

    let mut p = base.clone();
    p.hands[0].trigger = f32::NAN;
    cases.push(("nan_trigger", p));

    let mut p = base.clone();
    p.hands[0].grip = f32::NEG_INFINITY;
    cases.push(("inf_grip", p));

    let mut p = base.clone();
    p.hands[1].thumbstick[0] = f32::NAN;
    cases.push(("nan_thumbstick", p));

    let mut p = base.clone();
    p.hands[1].thumbstick[0] = 1e20;
    cases.push(("huge_thumbstick", p));

    let mut p = base;
    p.hands[0].trigger = 2.5;
    cases.push(("out_of_range_trigger", p));

    for (name, bad_pose) in cases {
        assert!(!bad_pose.is_valid(), "{name} should be invalid");
        let bytes = encode_client_message(&m4d_vr::ClientMessage::PoseInput(Box::new(bad_pose)));
        assert!(
            matches!(
                decode_client_message(&bytes),
                Err(ProtocolError::InvalidPayload)
            ),
            "{name} must decode to InvalidPayload"
        );
    }

    let zero_eye = EyePoseFrustum {
        rot: [0.0, 0.0, 0.0, 0.0],
        ..EyePoseFrustum::default()
    };
    assert_eq!(zero_eye.rotation(), glam::Quat::IDENTITY);
}

#[test]
fn pin_throttle_exponential_backoff_isolation_reset_and_bound() {
    let throttle = PinThrottle::new();
    let t0 = Instant::now();
    let ip_a = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1));
    let ip_b = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 2));

    assert!(throttle.check_allowed(ip_a, t0));
    assert_eq!(throttle.record_failure(ip_a, t0), PIN_BASE_BACKOFF);
    assert!(!throttle.check_allowed(ip_a, t0 + Duration::from_millis(499)));
    assert!(throttle.check_allowed(ip_b, t0));
    assert!(throttle.check_allowed(ip_a, t0 + Duration::from_millis(500)));

    assert_eq!(throttle.record_failure(ip_a, t0), Duration::from_secs(1));
    assert_eq!(throttle.record_failure(ip_a, t0), Duration::from_secs(2));
    assert_eq!(throttle.record_failure(ip_a, t0), Duration::from_secs(4));
    assert_eq!(throttle.record_failure(ip_a, t0), Duration::from_secs(8));
    assert_eq!(throttle.record_failure(ip_a, t0), Duration::from_secs(16));
    assert_eq!(throttle.record_failure(ip_a, t0), PIN_MAX_BACKOFF);
    assert_eq!(throttle.record_failure(ip_a, t0), PIN_MAX_BACKOFF);

    throttle.record_success(ip_a);
    assert!(throttle.check_allowed(ip_a, t0));

    for i in 0..(MAX_TRACKED_THROTTLE_IPS + 20) {
        let oct2 = ((i / 250) + 1) as u8;
        let oct3 = (i % 250) as u8;
        throttle.record_failure(
            IpAddr::V4(Ipv4Addr::new(192, 168, oct2, oct3)),
            t0 + Duration::from_millis(i as u64),
        );
    }
    assert!(throttle.tracked_ips() <= MAX_TRACKED_THROTTLE_IPS);
}

#[test]
fn unauth_limiter_enforces_per_ip_and_total_caps_with_drop_release() {
    let limiter = new_unauth_ws_limiter();
    let ip1 = IpAddr::V4(Ipv4Addr::new(10, 0, 1, 1));
    let ip2 = IpAddr::V4(Ipv4Addr::new(10, 0, 1, 2));
    let ip3 = IpAddr::V4(Ipv4Addr::new(10, 0, 1, 3));

    assert_eq!(MAX_UNAUTH_WS_PER_IP, 2);
    assert_eq!(MAX_UNAUTH_WS_CONNS, 4);

    let g1 = limiter.try_acquire(ip1).unwrap();
    let g2 = limiter.try_acquire(ip1).unwrap();
    assert!(limiter.try_acquire(ip1).is_none());

    let g3 = limiter.try_acquire(ip2).unwrap();
    let g4 = limiter.try_acquire(ip2).unwrap();
    assert!(limiter.try_acquire(ip3).is_none());

    drop(g1);
    let _g5 = limiter.try_acquire(ip3).unwrap();
    drop((g2, g3, g4));

    let pre = new_pre_auth_limiter();
    assert_eq!(MAX_PRE_AUTH_PER_IP, 6);
    assert_eq!(MAX_PRE_AUTH_CONNS, 8);
    let guards: Vec<_> = (0..MAX_PRE_AUTH_PER_IP)
        .map(|_| pre.try_acquire(ip1).unwrap())
        .collect();
    assert!(pre.try_acquire(ip1).is_none());
    let _other_a = pre.try_acquire(ip2).unwrap();
    let _other_b = pre.try_acquire(ip2).unwrap();
    assert!(pre.try_acquire(ip3).is_none());
    drop(guards);
    assert!(pre.try_acquire(ip3).is_some());
}

#[test]
fn inbound_queue_coalesces_pose_and_ack_keeps_control_lossless_and_caps_session_events() {
    let q = InboundQueue::new();
    q.push_paired(1, true, false, true);
    for seq in 1..=1000u32 {
        q.push_pose(Box::new(valid_pose(1, seq)));
        q.push_ack(1, seq, seq % 5, seq + 10, if seq <= 400 { seq } else { 10 });
    }
    q.push_idr(1, IDR_REASON_DECODE_ERROR);
    q.push_idr(1, IDR_REASON_CODEC_FALLBACK);
    q.push_idr(1, IDR_REASON_DECODE_ERROR);

    let drained = q.drain();
    assert_eq!(drained.len(), 4);
    assert!(matches!(
        drained[0],
        LanEvent::ClientPaired { generation: 1, .. }
    ));
    assert!(matches!(
        drained[1],
        LanEvent::Message(m4d_vr::ClientMessage::RequestIdr {
            generation: 1,
            reason: IDR_REASON_CODEC_FALLBACK
        })
    ));
    assert!(matches!(
        drained[2],
        LanEvent::Message(m4d_vr::ClientMessage::FrameAck {
            generation: 1,
            frame_seq: 1000,
            shown_timepoint: 0,
            shown_placement_seq: 1010,
            menu_seq: 400,
        })
    ));
    assert!(matches!(
        &drained[3],
        LanEvent::Message(m4d_vr::ClientMessage::PoseInput(p)) if p.pose_seq == 1000
    ));

    q.push_pose(Box::new(valid_pose(2, 50)));
    q.push_disconnected(1);
    assert!(matches!(
        q.drain().as_slice(),
        [
            LanEvent::ClientDisconnected { generation: 1 },
            LanEvent::Message(m4d_vr::ClientMessage::PoseInput(_))
        ]
    ));

    q.push_pose(Box::new(valid_pose(2, 51)));
    assert!(q.push_session_event(2, 5));
    assert_eq!(q.drain().len(), 1);

    for _ in 0..MAX_PENDING_SESSION_EVENTS {
        assert!(q.push_session_event(2, 1));
    }
    assert!(!q.push_session_event(2, 1));
    q.push_paired(3, true, false, false);
    assert!(q.push_session_event(3, 1));
    let drained_takeover = q.drain();
    assert!(matches!(
        drained_takeover.as_slice(),
        [
            LanEvent::ClientPaired { generation: 3, .. },
            LanEvent::Message(m4d_vr::ClientMessage::SessionEvent {
                generation: 3,
                kind: 1
            })
        ]
    ));

    q.push_pose(Box::new(valid_pose(3, 99)));
    assert!(q.push_session_event(3, 250));
    assert_eq!(q.drain().len(), 2);
}

#[test]
fn pairing_url_ipv6_san_filtering_and_bind_addr_preservation() {
    assert_eq!(
        format_pairing_url(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)), 8443, "123456"),
        "https://192.168.1.20:8443/?pin=123456"
    );
    assert_eq!(
        format_pairing_url(IpAddr::V6(Ipv6Addr::LOCALHOST), 8443, "654321"),
        "https://[::1]:8443/?pin=654321"
    );

    assert!(is_stable_san_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));
    assert!(is_stable_san_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 5))));
    assert!(!is_stable_san_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 2))));
    assert!(is_stable_san_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
    assert!(is_stable_san_ip(IpAddr::V6(
        "fd12:3456:789a::1".parse().unwrap()
    )));
    assert!(!is_stable_san_ip(IpAddr::V6("fe80::1".parse().unwrap())));
    assert!(!is_stable_san_ip(IpAddr::V6(
        "2001:db8::1234".parse().unwrap()
    )));

    let ips = collect_lan_ips();
    assert!(ips.contains(&IpAddr::V4(Ipv4Addr::LOCALHOST)));
    assert!(ips.contains(&IpAddr::V6(Ipv6Addr::LOCALHOST)));
    assert!(ips.iter().all(|&ip| is_stable_san_ip(ip)));

    let v4_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 0);
    let srv_v4 = LanServer::bind(v4_addr, None).unwrap();
    assert_eq!(srv_v4.pairing().host_ip, IpAddr::V4(Ipv4Addr::LOCALHOST));

    let v6_addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 0);
    if let Ok(srv_v6) = LanServer::bind(v6_addr, None) {
        assert_eq!(srv_v6.pairing().host_ip, IpAddr::V6(Ipv6Addr::LOCALHOST));
        assert!(srv_v6.pairing().url.starts_with("https://[::1]:"));
    }
}
