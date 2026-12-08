use m4d_testkit::goldens::assert_golden_text;
use m4d_vr::CreditPipeline;
use m4d_vr::lan::pipeline::FRAME_WATCHDOG_TIMEOUT;
use m4d_vr::lan::protocol::{
    BTN_GRIP, BTN_TRIGGER, CODEC_ZSTD_RGBA8, CTRL_SWITCH_AR, ClientMessage, ControllerSample,
    EyePoseFrustum, FRAME_FLAG_FOVEATED, FRAME_FLAG_KEYFRAME, FRAME_FLAG_PASSTHROUGH,
    IndicatorSphere, PoseInputData, SceneOverlayPacket, ServerMessage, StereoFramePacket,
    decode_client_message, decode_server_message, encode_client_message, encode_server_message,
};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn hex_decode(s: &str) -> Vec<u8> {
    assert!(s.len().is_multiple_of(2));
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn canonical_client_messages() -> Vec<(&'static str, ClientMessage)> {
    vec![
        (
            "pair_request",
            ClientMessage::PairRequest {
                pin: *b"123456",
                supports_h264: true,
                supports_hevc: false,
                supports_ar: true,
            },
        ),
        (
            "pose_input",
            ClientMessage::PoseInput(Box::new(PoseInputData {
                generation: 7,
                pose_seq: 42,
                timestamp_us: 1_234_567,
                mode_ar: true,
                head_pos: [0.1, 1.5, -0.2],
                head_rot: [0.0, 0.0, 0.0, 1.0],
                eyes: [
                    EyePoseFrustum {
                        pos: [-0.032, 1.5, -0.2],
                        rot: [0.0, 0.0, 0.0, 1.0],
                        tan_left: -1.0,
                        tan_right: 0.8,
                        tan_bottom: -0.9,
                        tan_top: 0.9,
                    },
                    EyePoseFrustum {
                        pos: [0.032, 1.5, -0.2],
                        rot: [0.0, 0.0, 0.0, 1.0],
                        tan_left: -0.8,
                        tan_right: 1.0,
                        tan_bottom: -0.9,
                        tan_top: 0.9,
                    },
                ],
                hands: [
                    ControllerSample {
                        connected: true,
                        grip_pos: [-0.25, 1.2, -0.4],
                        grip_rot: [0.0, 0.0, 0.0, 1.0],
                        aim_pos: [-0.24, 1.21, -0.41],
                        aim_rot: [0.0, 0.0, 0.0, 1.0],
                        trigger: 0.75,
                        grip: 0.25,
                        thumbstick: [0.5, -0.5],
                        buttons: BTN_TRIGGER | BTN_GRIP,
                    },
                    ControllerSample::default(),
                ],
                reference_reset_seq: 3,
            })),
        ),
        (
            "frame_ack",
            ClientMessage::FrameAck {
                generation: 7,
                frame_seq: 99,
                shown_timepoint: 4,
                shown_placement_seq: 11,
                menu_seq: 5,
            },
        ),
        (
            "request_idr",
            ClientMessage::RequestIdr {
                generation: 7,
                reason: 2,
            },
        ),
        (
            "session_event",
            ClientMessage::SessionEvent {
                generation: 7,
                kind: 1,
            },
        ),
    ]
}

fn canonical_server_messages() -> Vec<(&'static str, ServerMessage)> {
    vec![
        (
            "pair_response",
            ServerMessage::PairResponse {
                accepted: true,
                generation: 7,
                config_json: r#"{"mode":"vr"}"#.to_string(),
            },
        ),
        (
            "stereo_frame",
            ServerMessage::StereoFrame(StereoFramePacket {
                generation: 7,
                frame_seq: 99,
                timepoint: 4,
                placement_seq: 11,
                codec: CODEC_ZSTD_RGBA8,
                flags: FRAME_FLAG_KEYFRAME | FRAME_FLAG_PASSTHROUGH | FRAME_FLAG_FOVEATED,
                eye_width: 512,
                eye_height: 512,
                foveation_strength: 3.0,
                foveation_overscan: 1.18,
                foveation_centers: [[0.05, -0.02], [-0.05, -0.02]],
                source_eyes: [EyePoseFrustum::default(), EyePoseFrustum::default()],
                video_payload: vec![0xDE, 0xAD, 0xBE, 0xEF],
                alpha_payload: vec![0xCA, 0xFE],
            }),
        ),
        (
            "menu_texture",
            ServerMessage::MenuTexture {
                generation: 7,
                menu_seq: 5,
                width: 1024,
                height: 1280,
                zstd_rgba8: vec![1, 2, 3, 4, 5],
            },
        ),
        (
            "scene_overlay",
            ServerMessage::SceneOverlay(SceneOverlayPacket {
                generation: 7,
                menu_visible: true,
                menu_pose_pos: [-0.2, 1.3, -0.5],
                menu_pose_rot: [0.0, 0.0, 0.0, 1.0],
                menu_size_m: [0.36, 0.45],
                laser_active: true,
                laser_origin: [0.2, 1.3, -0.3],
                laser_hit: [-0.1, 1.3, -0.5],
                laser_hit_valid: true,
                left_indicator: IndicatorSphere {
                    visible: true,
                    pos: [-0.25, 1.2, -0.4],
                    radius_m: 0.008,
                    color_rgba: [0.1, 0.8, 0.2, 1.0],
                },
                right_indicator: IndicatorSphere::default(),
                label_indicator: IndicatorSphere {
                    visible: true,
                    pos: [0.25, 1.2, -0.4],
                    radius_m: 0.01,
                    color_rgba: [1.0, 0.2, 0.2, 1.0],
                },
                ceiling_light: IndicatorSphere::default(),
            }),
        ),
        (
            "control_command",
            ServerMessage::ControlCommand {
                generation: 7,
                kind: CTRL_SWITCH_AR,
            },
        ),
    ]
}

#[test]
fn wire_protocol_golden_vectors_and_rust_js_receiver_compatibility() {
    let client_msgs = canonical_client_messages();
    let server_msgs = canonical_server_messages();

    let mut golden_map = serde_json::Map::new();
    for (name, msg) in &client_msgs {
        let bytes = encode_client_message(msg);
        assert_eq!(&decode_client_message(&bytes).unwrap(), msg);
        golden_map.insert(
            name.to_string(),
            serde_json::Value::String(hex_encode(&bytes)),
        );
    }
    for (name, msg) in &server_msgs {
        let bytes = encode_server_message(msg);
        assert_eq!(&decode_server_message(&bytes).unwrap(), msg);
        golden_map.insert(
            name.to_string(),
            serde_json::Value::String(hex_encode(&bytes)),
        );
    }
    let golden_json = serde_json::to_string_pretty(&golden_map).unwrap() + "\n";
    let golden_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
        .join("wire_v1.json");
    assert_golden_text(&golden_path, &golden_json);

    let decode_js = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("receiver")
        .join("decode.js");
    let node_check = Command::new("node").arg("--version").output();
    if !matches!(node_check, Ok(ref o) if o.status.success()) {
        return;
    }

    let server_hex_json = serde_json::to_string(
        &server_msgs
            .iter()
            .map(|(k, m)| (*k, hex_encode(&encode_server_message(m))))
            .collect::<std::collections::HashMap<_, _>>(),
    )
    .unwrap();

    let script = r#"
import assert from "node:assert/strict";
import { pathToFileURL } from "node:url";

const [decodeJsPath, serverJson] = process.argv.slice(1);
const mod = await import(pathToFileURL(decodeJsPath).href);
const fromHex = (h) => {
  const u8 = new Uint8Array(h.length / 2);
  for (let i = 0; i < u8.length; i++) u8[i] = parseInt(h.slice(i * 2, i * 2 + 2), 16);
  return u8.buffer;
};
const toHex = (ab) => Array.from(new Uint8Array(ab), (b) => b.toString(16).padStart(2, "0")).join("");

const near = (a, b, eps = 1e-5) => assert.ok(Math.abs(a - b) <= eps, `${a} !~= ${b}`);
const nearArr = (a, b) => {
  assert.equal(a.length, b.length);
  for (let i = 0; i < a.length; i++) near(a[i], b[i]);
};

const srv = JSON.parse(serverJson);
const pair = mod.decodeServerMessage(fromHex(srv.pair_response));
assert.equal(pair.tag, mod.MSG_PAIR_RESP);
assert.equal(pair.accepted, true);
assert.equal(pair.generation, 7);
assert.equal(JSON.parse(pair.configJson).mode, "vr");

const sf = mod.decodeServerMessage(fromHex(srv.stereo_frame));
assert.equal(sf.tag, mod.MSG_STEREO_FRAME);
assert.equal(sf.generation, 7);
assert.equal(sf.frameSeq, 99);
assert.equal(sf.timepoint, 4);
assert.equal(sf.placementSeq, 11);
assert.equal(sf.codec, mod.CODEC_ZSTD_RGBA8);
assert.equal(sf.flags, 7);
assert.equal(sf.eyeWidth, 512);
assert.equal(sf.eyeHeight, 512);
near(sf.fovStrength, 3.0);
near(sf.fovOverscan, 1.18);
nearArr(sf.fovCenters[0], [0.05, -0.02]);
nearArr(sf.fovCenters[1], [-0.05, -0.02]);
assert.equal(sf.sourceEyes.length, 2);
nearArr(sf.sourceEyes[0].pos, [0, 1.6, 0]);
nearArr(sf.sourceEyes[0].rot, [0, 0, 0, 1]);
assert.equal(toHex(sf.videoPayload), "deadbeef");
assert.equal(toHex(sf.alphaPayload), "cafe");

const menu = mod.decodeServerMessage(fromHex(srv.menu_texture));
assert.equal(menu.tag, mod.MSG_MENU_TEX);
assert.equal(menu.generation, 7);
assert.equal(menu.menuSeq, 5);
assert.equal(menu.width, 1024);
assert.equal(menu.height, 1280);
assert.equal(toHex(menu.payload), "0102030405");

const ov = mod.decodeServerMessage(fromHex(srv.scene_overlay));
assert.equal(ov.tag, mod.MSG_SCENE_OVERLAY);
assert.equal(ov.generation, 7);
assert.equal(ov.menuVisible, true);
nearArr(ov.menuPos, [-0.2, 1.3, -0.5]);
nearArr(ov.menuRot, [0, 0, 0, 1]);
nearArr(ov.menuSize, [0.36, 0.45]);
assert.equal(ov.laserActive, true);
nearArr(ov.laserOrigin, [0.2, 1.3, -0.3]);
nearArr(ov.laserHit, [-0.1, 1.3, -0.5]);
assert.equal(ov.laserHitValid, true);
assert.equal(ov.leftIndicator.visible, true);
nearArr(ov.leftIndicator.pos, [-0.25, 1.2, -0.4]);
near(ov.leftIndicator.radius, 0.008);
nearArr(ov.leftIndicator.color, [0.1, 0.8, 0.2, 1.0]);
assert.equal(ov.rightIndicator.visible, false);
assert.equal(ov.labelIndicator.visible, true);
nearArr(ov.labelIndicator.pos, [0.25, 1.2, -0.4]);
near(ov.labelIndicator.radius, 0.01);
nearArr(ov.labelIndicator.color, [1.0, 0.2, 0.2, 1.0]);
assert.equal(ov.ceilingLight.visible, false);

const ctrl = mod.decodeServerMessage(fromHex(srv.control_command));
assert.equal(ctrl.tag, mod.MSG_CTRL_CMD);
assert.equal(ctrl.generation, 7);
assert.equal(ctrl.kind, 1);

const jsClient = {
  pair_request: toHex(mod.encodePairRequest("123456", { h264: true, hevc: false, ar: true })),
  frame_ack: toHex(mod.encodeFrameAck(7, 99, 4, 11, 5)),
  request_idr: toHex(mod.encodeRequestIdr(7, 2)),
  session_event: toHex(mod.encodeSessionEvent(7, 1)),
  pose_input: toHex(mod.encodePoseInput({
    generation: 7,
    poseSeq: 42,
    timestampUs: 1234567,
    modeAr: true,
    headPos: [0.1, 1.5, -0.2],
    headRot: [0, 0, 0, 1],
    eyes: [
      { pos: [-0.032, 1.5, -0.2], rot: [0, 0, 0, 1], tanLeft: -1.0, tanRight: 0.8, tanBottom: -0.9, tanTop: 0.9 },
      { pos: [0.032, 1.5, -0.2], rot: [0, 0, 0, 1], tanLeft: -0.8, tanRight: 1.0, tanBottom: -0.9, tanTop: 0.9 },
    ],
    hands: [
      {
        connected: true,
        gripPos: [-0.25, 1.2, -0.4],
        gripRot: [0, 0, 0, 1],
        aimPos: [-0.24, 1.21, -0.41],
        aimRot: [0, 0, 0, 1],
        trigger: 0.75,
        grip: 0.25,
        thumbstick: [0.5, -0.5],
        buttons: 3,
      },
      {
        connected: false,
        gripPos: [0, 0, 0],
        gripRot: [0, 0, 0, 0],
        aimPos: [0, 0, 0],
        aimRot: [0, 0, 0, 0],
        trigger: 0,
        grip: 0,
        thumbstick: [0, 0],
        buttons: 0,
      },
    ],
    referenceResetSeq: 3,
  })),
};
process.stdout.write(JSON.stringify(jsClient));
"#;

    let output = Command::new("node")
        .arg("--input-type=module")
        .arg("-e")
        .arg(script)
        .arg(&decode_js)
        .arg(&server_hex_json)
        .output()
        .expect("spawn node for JS receiver cross-check");
    assert!(
        output.status.success(),
        "Node.js decode.js verification failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );

    let js_encoded: std::collections::HashMap<String, String> =
        serde_json::from_slice(&output.stdout).unwrap();
    for (name, expected_msg) in &client_msgs {
        let js_bytes = hex_decode(&js_encoded[*name]);
        let rust_bytes = encode_client_message(expected_msg);
        assert_eq!(
            js_bytes, rust_bytes,
            "JS encode_{name} bytes diverged from Rust protocol.rs"
        );
        assert_eq!(&decode_client_message(&js_bytes).unwrap(), expected_msg);
    }
}

#[test]
fn credit_pipeline_enforces_two_frame_cap_and_watchdog_idr() {
    let t0 = Instant::now();
    let mut pipe = CreditPipeline::new(1);
    assert!(pipe.take_pending_idr());
    assert!(!pipe.take_pending_idr());

    assert_eq!(pipe.acquire_frame_seq(t0), Some(1));
    assert_eq!(pipe.acquire_frame_seq(t0), Some(2));
    assert_eq!(pipe.acquire_frame_seq(t0), None);
    assert_eq!(pipe.in_flight_frames(), 2);

    pipe.on_ack(1, 1, 7, 3, 0);
    assert_eq!(pipe.in_flight_frames(), 1);
    assert_eq!(pipe.shown_timepoint(), Some(7));
    assert_eq!(pipe.shown_placement_seq(), 3);
    assert_eq!(pipe.acquire_frame_seq(t0), Some(3));
    assert_eq!(pipe.acquire_frame_seq(t0), None);

    let after_timeout = t0 + FRAME_WATCHDOG_TIMEOUT + Duration::from_millis(10);
    assert!(pipe.check_watchdog(after_timeout));
    assert_eq!(pipe.in_flight_frames(), 0);
    assert_eq!(pipe.watchdog_trips(), 1);
    assert!(pipe.take_pending_idr());
    assert_eq!(pipe.acquire_frame_seq(after_timeout), Some(4));
}

#[test]
fn credit_pipeline_reset_in_flight_release_menu_and_rejects_stale_or_future_acks() {
    let t0 = Instant::now();
    let mut pipe = CreditPipeline::new(1);
    assert!(pipe.take_pending_idr());

    assert_eq!(pipe.acquire_menu_seq(t0), Some(1));
    assert!(!pipe.can_send_menu(t0));
    pipe.release_menu_seq(1);
    assert!(pipe.can_send_menu(t0));
    assert_eq!(pipe.acquire_menu_seq(t0), Some(2));

    assert_eq!(pipe.acquire_frame_seq(t0), Some(1));
    assert_eq!(pipe.acquire_frame_seq(t0), Some(2));
    pipe.on_ack(1, 999, 5, 8, 999);
    assert_eq!(pipe.in_flight_frames(), 2);
    assert_eq!(pipe.shown_timepoint(), None);
    assert!(!pipe.can_send_menu(t0));

    pipe.on_ack(1, 2, 4, 10, 2);
    assert_eq!(pipe.in_flight_frames(), 0);
    assert_eq!(pipe.shown_timepoint(), Some(4));
    assert_eq!(pipe.shown_placement_seq(), 10);

    pipe.on_ack(1, 1, 0, 1, 0);
    assert_eq!(pipe.shown_timepoint(), Some(4));
    assert_eq!(pipe.shown_placement_seq(), 10);

    assert_eq!(pipe.acquire_frame_seq(t0), Some(3));
    assert_eq!(pipe.acquire_frame_seq(t0), Some(4));
    assert_eq!(
        pipe.acquire_menu_seq(t0 + Duration::from_millis(40)),
        Some(3)
    );
    assert!(!pipe.can_send_frame(t0));
    assert!(!pipe.can_send_menu(t0));

    pipe.reset_in_flight();
    assert_eq!(pipe.in_flight_frames(), 0);
    assert!(pipe.can_send_frame(t0));
    assert!(pipe.can_send_menu(t0));
    assert!(pipe.take_pending_idr());
    assert_eq!(pipe.shown_timepoint(), None);

    pipe.on_ack(1, 4, 2, 9, 0);
    assert_eq!(pipe.shown_timepoint(), None);

    assert_eq!(pipe.acquire_frame_seq(t0), Some(5));
    pipe.on_ack(1, 5, 3, 12, 0);
    assert_eq!(pipe.shown_timepoint(), Some(3));
    assert_eq!(pipe.shown_placement_seq(), 12);
}

#[test]
fn js_receiver_decoder_and_zstd_worker_state_machine() {
    let node_check = Command::new("node").arg("--version").output();
    if !matches!(node_check, Ok(ref o) if o.status.success()) {
        return;
    }
    let receiver_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("receiver");
    let decode_js = receiver_dir.join("decode.js");
    let worker_js = receiver_dir.join("zstd-worker.js");
    let wasm_path = receiver_dir.join("zstd.wasm");
    let raw_rgba: Vec<u8> = (0..64u8)
        .map(|i| i.wrapping_mul(17).wrapping_add(3))
        .collect();
    let compressed_rgba = m4d_video_enc::lossless::compress_zstd_mt(&raw_rgba, 1, 1).unwrap();
    let raw_hex = hex_encode(&raw_rgba);
    let comp_hex = hex_encode(&compressed_rgba);

    let script = r#"
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const [decodeJsPath, workerJsPath, wasmPath, rawHex, compHex] = process.argv.slice(1);
const fromHex = (h) => {
  const u8 = new Uint8Array(h.length / 2);
  for (let i = 0; i < u8.length; i++) u8[i] = parseInt(h.slice(i * 2, i * 2 + 2), 16);
  return u8;
};
const toHex = (ab) => Array.from(new Uint8Array(ab), (b) => b.toString(16).padStart(2, "0")).join("");

let fakeNow = 1000;
globalThis.performance = { now: () => fakeNow };

class FakeWorker {
  constructor() {
    this.posted = [];
    this.onmessage = null;
    FakeWorker.instances.push(this);
  }
  postMessage(msg) {
    this.posted.push(msg);
  }
  emit(data) {
    if (this.onmessage) this.onmessage({ data });
  }
}
FakeWorker.instances = [];
globalThis.Worker = FakeWorker;

class FakeEncodedVideoChunk {
  constructor(init) {
    Object.assign(this, init);
  }
}
globalThis.EncodedVideoChunk = FakeEncodedVideoChunk;

class FakeVideoDecoder {
  constructor(init) {
    this.init = init;
    this.state = "unconfigured";
    this.decoded = [];
    this.closed = false;
    FakeVideoDecoder.instances.push(this);
  }
  configure(cfg) {
    this.cfg = cfg;
    this.state = "configured";
  }
  decode(chunk) {
    this.decoded.push(chunk);
  }
  close() {
    this.closed = true;
    this.state = "closed";
  }
}
FakeVideoDecoder.instances = [];
globalThis.VideoDecoder = FakeVideoDecoder;

const mod = await import(pathToFileURL(decodeJsPath).href);
const emittedStereo = [];
const emittedMenu = [];
const idrReasons = [];
const dec = new mod.FramePipelineDecoder(
  (f) => emittedStereo.push(f.meta.frameSeq),
  (m) => emittedMenu.push(m.seq),
  (r) => idrReasons.push(r)
);
const worker = FakeWorker.instances[0];

const makeMsg = (seq, codec, flags, withAlpha = false) => ({
  frameSeq: seq,
  timepoint: seq,
  placementSeq: seq,
  codec,
  flags,
  eyeWidth: 8,
  eyeHeight: 8,
  fovStrength: 0,
  fovOverscan: 1,
  fovCenters: [[0, 0], [0, 0]],
  sourceEyes: [],
  videoPayload: new ArrayBuffer(16),
  alphaPayload: withAlpha ? new ArrayBuffer(8) : null,
});

dec.submitStereo(makeMsg(1, mod.CODEC_H264, 0, true));
assert.equal(FakeVideoDecoder.instances.length, 0);
assert.equal(worker.posted.length, 0);
assert.equal(dec.alphaBySeq.size, 0);
assert.equal(idrReasons.length, 1);

dec.submitStereo(makeMsg(2, mod.CODEC_H264, 1, true));
assert.equal(FakeVideoDecoder.instances.length, 1);
const vd1 = FakeVideoDecoder.instances[0];
assert.equal(worker.posted.length, 1);
const alphaEpoch1 = worker.posted[0].epoch;

dec.submitStereo(makeMsg(2, mod.CODEC_H264, 1, true));
assert.equal(vd1.decoded.length, 1);

fakeNow += 1500;
dec.checkWatchdog();
assert.equal(vd1.closed, true);
assert.equal(dec.decoder, null);
assert.equal(dec.lastSubmitMs, 0);
assert.equal(dec.awaitingOutput, false);

worker.emit({ kind: "alpha", epoch: alphaEpoch1, seq: 2, data: new ArrayBuffer(128) });
assert.equal(dec.alphaBySeq.size, 0);

dec.submitStereo(makeMsg(3, mod.CODEC_H264, 0, true));
assert.equal(FakeVideoDecoder.instances.length, 1);
dec.checkWatchdog();
assert.equal(dec.decoder, null);

fakeNow += 500;
dec.submitStereo(makeMsg(4, mod.CODEC_H264, 1, false));
assert.equal(FakeVideoDecoder.instances.length, 2);
const vd2 = FakeVideoDecoder.instances[1];
let closedStale = false;
vd1.init.output({ timestamp: 4, close: () => { closedStale = true; } });
assert.equal(closedStale, true);
assert.equal(emittedStereo.length, 0);
vd1.init.error(new Error("stale"));
assert.equal(vd2.closed, false);

let closed4 = false;
vd2.init.output({ timestamp: 4, close: () => { closed4 = true; } });
assert.equal(closed4, true);
assert.deepEqual(emittedStereo, [4]);

dec.submitStereo(makeMsg(10, mod.CODEC_ZSTD_RGBA8, 1, false));
assert.equal(vd2.closed, true);
const zstdMsg10 = worker.posted[worker.posted.length - 1];
dec.submitStereo(makeMsg(11, mod.CODEC_H264, 1, false));
const vd3 = FakeVideoDecoder.instances[2];
vd3.init.output({ timestamp: 11, close: () => {} });
assert.deepEqual(emittedStereo, [4, 11]);
worker.emit({ kind: "rgba", epoch: zstdMsg10.epoch, seq: 10, data: new ArrayBuffer(8 * 2 * 8 * 4) });
assert.deepEqual(emittedStereo, [4, 11]);

dec.submitStereo(makeMsg(12, mod.CODEC_ZSTD_RGBA8, 1, false));
const zstdMsg12 = worker.posted[worker.posted.length - 1];
worker.emit({ kind: "rgba", epoch: zstdMsg12.epoch, seq: 12, error: "bad zstd" });
assert.equal(dec.ring.has(12), false);

dec.resetSession();
dec.submitStereo(makeMsg(1, mod.CODEC_ZSTD_RGBA8, 1, false));
const gen2Msg1 = worker.posted[worker.posted.length - 1];
worker.emit({ kind: "rgba", epoch: gen2Msg1.epoch, seq: 1, data: new ArrayBuffer(8 * 2 * 8 * 4) });
assert.deepEqual(emittedStereo, [4, 11, 1]);

const realWasmBytes = readFileSync(wasmPath);
const compBytes = fromHex(compHex);
let fetchAttempts = 0;
let liveAllocs = 0;
let forceTrap = false;
const origInstantiate = WebAssembly.instantiate.bind(WebAssembly);
globalThis.WebAssembly = {
  ...WebAssembly,
  instantiate: async (bytes, imports) => {
    const res = await origInstantiate(bytes, imports);
    const real = res.instance.exports;
    return {
      ...res,
      instance: {
        exports: {
          memory: real.memory,
          alloc: (n) => {
            const p = real.alloc(n);
            if (p) liveAllocs += 1;
            return p;
          },
          dealloc: (p, n) => {
            liveAllocs -= 1;
            return real.dealloc(p, n);
          },
          decompress: (sp, sl, dp, el) => {
            if (forceTrap) throw new Error("wasm trap");
            return real.decompress(sp, sl, dp, el);
          },
        },
      },
    };
  },
};
globalThis.fetch = async () => {
  fetchAttempts += 1;
  if (fetchAttempts === 1) return { ok: false, status: 503 };
  return {
    ok: true,
    arrayBuffer: async () => realWasmBytes.buffer.slice(realWasmBytes.byteOffset, realWasmBytes.byteOffset + realWasmBytes.byteLength),
  };
};
const workerReplies = [];
const selfObj = {
  postMessage: (m) => workerReplies.push(m),
  onmessage: null,
};
const workerCode = readFileSync(workerJsPath, "utf8");
new Function("self", workerCode)(selfObj);

await selfObj.onmessage({ data: { kind: "rgba", epoch: 1, seq: 1, width: 4, height: 4, expectedLen: 64, compressed: compBytes.slice().buffer } });
assert.ok(workerReplies[0].error);
assert.equal(liveAllocs, 0);

await selfObj.onmessage({ data: { kind: "rgba", epoch: 1, seq: 2, width: 4, height: 4, expectedLen: 64, compressed: compBytes.slice().buffer } });
assert.equal(workerReplies[1].error, undefined);
assert.equal(toHex(workerReplies[1].data), rawHex);
assert.equal(liveAllocs, 0);

await selfObj.onmessage({ data: { kind: "rgba", epoch: 1, seq: 3, width: 4, height: 4, expectedLen: 128, compressed: compBytes.slice().buffer } });
assert.ok(workerReplies[2].error.includes("mismatch"));
assert.equal(liveAllocs, 0);

forceTrap = true;
await selfObj.onmessage({ data: { kind: "rgba", epoch: 1, seq: 4, width: 4, height: 4, expectedLen: 64, compressed: compBytes.slice().buffer } });
assert.ok(workerReplies[3].error.includes("wasm trap"));
assert.equal(liveAllocs, 0);
"#;

    let output = Command::new("node")
        .arg("--input-type=module")
        .arg("-e")
        .arg(script)
        .arg(&decode_js)
        .arg(&worker_js)
        .arg(&wasm_path)
        .arg(&raw_hex)
        .arg(&comp_hex)
        .output()
        .expect("spawn node for JS state-machine verification");
    assert!(
        output.status.success(),
        "JS receiver state-machine test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
