use glam::{DQuat, DVec3};
use m4d_render::{GpuContext, VolumeRenderer};
use m4d_testkit::packages::build_vr_2t_pkg;
use m4d_viewer::{ChannelSelection, MemoryBudgets, SegTool, ViewerCommand, ViewerSession};
use m4d_vr::lan::protocol::{
    ClientMessage, ServerMessage, decode_server_message, encode_client_message,
    encode_server_message,
};
use m4d_vr::{
    BTN_GRIP, BTN_TRIGGER, ControllerSample, EyePoseFrustum, GRIP_CONTACT_OFFSET_M, PoseInputData,
    VrCompression, VrController, VrPreferences, VrSessionState,
};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tempfile::tempdir;
use tungstenite::Message;

static SHARED_GPU: OnceLock<GpuContext> = OnceLock::new();

fn shared_gpu() -> &'static GpuContext {
    SHARED_GPU.get_or_init(|| GpuContext::new_headless().expect("headless GPU"))
}

#[derive(Debug)]
struct AcceptAnyCert;

impl ServerCertVerifier for AcceptAnyCert {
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

fn hand_with_tip_at(tip_room: DVec3, buttons: u16) -> ControllerSample {
    let pos = tip_room - GRIP_CONTACT_OFFSET_M;
    let rot = DQuat::IDENTITY;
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
        grip: if (buttons & BTN_GRIP) != 0 { 1.0 } else { 0.0 },
        thumbstick: [0.0, 0.0],
        buttons,
    }
}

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
    session.annotations_mut().seg_tool = SegTool::PaintBrush;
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

#[test]
fn js_receiver_app_visibilitychange_and_pose_gating() {
    if Command::new("node").arg("--version").output().is_err() {
        return;
    }
    let dir = tempdir().unwrap();
    let app_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("receiver/app.js");
    let decode_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("receiver/decode.js");
    let gl_stub = dir.path().join("gl.js");
    std::fs::write(
        &gl_stub,
        "export class XrGlRenderer { constructor(gl) { this.gl = gl; } uploadStereo() {} uploadMenu() {} renderEye() {} dispose() {} }\n",
    )
    .unwrap();
    let patched_app = dir.path().join("app_patched.mjs");

    let pair_resp_bytes = encode_server_message(&ServerMessage::PairResponse {
        accepted: true,
        generation: 1,
        config_json: "{}".to_string(),
    });
    let pair_resp_hex: String = pair_resp_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let driver = dir.path().join("driver.mjs");
    std::fs::write(
        &driver,
        r#"
import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [appPath, decodePath, glStubPath, patchedPath, pairHex] = process.argv.slice(2);
const decodeUrl = pathToFileURL(decodePath).href;
const glUrl = pathToFileURL(glStubPath).href;
const patchedSrc = readFileSync(appPath, "utf8")
  .replace('"/decode.js"', JSON.stringify(decodeUrl))
  .replace('"/gl.js"', JSON.stringify(glUrl));
writeFileSync(patchedPath, patchedSrc);
const appUrl = pathToFileURL(patchedPath).href;
const pairBytes = new Uint8Array(pairHex.match(/../g).map((h) => parseInt(h, 16)));
const elements = {
  pin: { value: "123456" },
  connectBtn: { onclick: null },
  enterVrBtn: { disabled: true, onclick: null },
  enterArBtn: { disabled: true, onclick: null },
  status: { textContent: "" },
  xrCanvas: {
    getContext: () => ({
      FRAMEBUFFER: 1, COLOR_BUFFER_BIT: 2, DEPTH_BUFFER_BIT: 4,
      makeXRCompatible: async () => {},
      bindFramebuffer() {}, clearColor() {}, clear() {}, viewport() {},
    }),
  },
};
globalThis.document = { getElementById: (id) => elements[id] };
globalThis.location = { search: "", protocol: "https:", host: "127.0.0.1:8443" };
globalThis.performance = { now: () => 1000 };
globalThis.Worker = class { postMessage() {} };
globalThis.XRWebGLLayer = class {
  constructor() { this.framebuffer = {}; }
  getViewport() { return { x: 0, y: 0, width: 64, height: 64 }; }
};

let sent = [];
let activeSock = null;
class FakeWS {
  static OPEN = 1;
  constructor() {
    this.readyState = 1;
    activeSock = this;
  }
  send(buf) { sent.push(new Uint8Array(buf)); }
  close() { this.readyState = 3; }
}
globalThis.WebSocket = FakeWS;

let nextVis = "visible";
let lastXrSession = null;
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  value: {
    xr: {
      isSessionSupported: async () => true,
      requestSession: async () => {
        const s = {
          visibilityState: nextVis,
          onend: null,
          onvisibilitychange: null,
          rafCb: null,
          ended: false,
          renderState: { baseLayer: null },
          inputSources: [],
          updateRenderState(rs) { this.renderState = rs; },
          requestReferenceSpace: async () => ({ onreset: null }),
          requestAnimationFrame(cb) { this.rafCb = cb; },
          async end() { this.ended = true; if (this.onend) this.onend(); },
        };
        lastXrSession = s;
        return s;
      },
    },
  },
});

await import(appUrl);
await new Promise((r) => setTimeout(r, 10));
activeSock.onopen();
activeSock.onmessage({ data: pairBytes.buffer });

const makeFrame = (session) => ({
  session,
  getViewerPose: () => ({
    transform: { position: { x: 0, y: 1.5, z: 0 }, orientation: { x: 0, y: 0, z: 0, w: 1 } },
    views: [0, 1].map(() => ({
      transform: {
        position: { x: 0, y: 1.5, z: 0 },
        orientation: { x: 0, y: 0, z: 0, w: 1 },
        inverse: { matrix: new Float32Array(16) },
      },
      projectionMatrix: new Float32Array([1,0,0,0, 0,1,0,0, 0,0,-1,-1, 0,0,-0.1,0]),
    })),
  }),
});

sent = [];
nextVis = "visible";
elements.enterVrBtn.onclick();
await new Promise((r) => setTimeout(r, 15));
assert.equal(sent.length, 1);
assert.equal(sent[0][1], 0x05);
assert.equal(sent[0][6], 1);

sent = [];
lastXrSession.rafCb(16, makeFrame(lastXrSession));
assert.equal(sent.some((m) => m[1] === 0x02), true);

sent = [];
lastXrSession.visibilityState = "visible-blurred";
lastXrSession.onvisibilitychange();
assert.equal(sent.length, 1);
assert.equal(sent[0][1], 0x05);
assert.equal(sent[0][6], 3);

sent = [];
lastXrSession.rafCb(32, makeFrame(lastXrSession));
assert.equal(sent.some((m) => m[1] === 0x02), false);

sent = [];
lastXrSession.visibilityState = "visible";
lastXrSession.onvisibilitychange();
assert.equal(sent.length, 1);
assert.equal(sent[0][1], 0x05);
assert.equal(sent[0][6], 4);

sent = [];
lastXrSession.rafCb(48, makeFrame(lastXrSession));
assert.equal(sent.some((m) => m[1] === 0x02), true);

sent = [];
nextVis = "visible-blurred";
elements.enterVrBtn.onclick();
await new Promise((r) => setTimeout(r, 15));
const evKinds = sent.filter((m) => m[1] === 0x05).map((m) => m[6]);
assert.deepEqual(evKinds.slice(-2), [1, 3]);
sent = [];
lastXrSession.rafCb(64, makeFrame(lastXrSession));
assert.equal(sent.some((m) => m[1] === 0x02), false);

const closingSession = lastXrSession;
activeSock.onclose();
assert.equal(closingSession.onvisibilitychange, null);
assert.equal(closingSession.onend, null);
"#,
    )
    .unwrap();

    let out = Command::new("node")
        .arg(&driver)
        .arg(&app_path)
        .arg(&decode_path)
        .arg(&gl_stub)
        .arg(&patched_app)
        .arg(&pair_resp_hex)
        .output()
        .expect("node must run receiver visibility test");
    assert!(
        out.status.success(),
        "node receiver test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
