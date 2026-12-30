use m4d_vr::lan::protocol::{ServerMessage, encode_server_message};
use std::process::Command;
use tempfile::tempdir;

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
        "export const glState = { disposed: 0 }; export class XrGlRenderer { constructor(gl) { this.gl = gl; } uploadStereo() {} uploadMenu() {} renderEye() {} dispose() { glState.disposed += 1; } }\n",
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
const requestedModes = [];
Object.defineProperty(globalThis, "navigator", {
  configurable: true,
  value: {
    xr: {
      isSessionSupported: async () => true,
      requestSession: async (mode) => {
        requestedModes.push(mode);
        const s = {
          mode,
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

const probedCodecs = [];
globalThis.VideoDecoder = {
  isConfigSupported: async ({ codec }) => {
    probedCodecs.push(codec);
    return { supported: codec === "avc1.640033" || codec === "hvc1.1.6.L153.90" };
  },
};
const { glState } = await import(glUrl);
const makeCtrlCmd = (gen, kind) => {
  const b = new ArrayBuffer(7);
  const dv = new DataView(b);
  dv.setUint8(0, 1); dv.setUint8(1, 0x85); dv.setUint32(2, gen, true); dv.setUint8(6, kind);
  return b;
};

await import(appUrl);
await new Promise((r) => setTimeout(r, 10));
activeSock.onopen();
activeSock.onmessage({ data: pairBytes.buffer });
assert.ok(probedCodecs.includes("avc1.640034"));
assert.ok(probedCodecs.includes("avc1.640033"));
assert.ok(probedCodecs.includes("hvc1.1.6.L156.90"));
assert.ok(probedCodecs.includes("hvc1.1.6.L153.90"));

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
const disposedBeforeClose = glState.disposed;
activeSock.onmessage({ data: makeCtrlCmd(1, 1) });
assert.equal(closingSession.ended, false);
activeSock.onmessage({ data: makeCtrlCmd(1, 2) });
assert.equal(closingSession.ended, false);

const onEndTarget = lastXrSession;
await onEndTarget.end();
assert.ok(glState.disposed > disposedBeforeClose);

nextVis = "visible";
elements.enterArBtn.onclick();
await new Promise((r) => setTimeout(r, 15));
const arSession = lastXrSession;
assert.equal(arSession.mode, "immersive-ar");
sent = [];
arSession.rafCb(72, makeFrame(arSession));
const poseBeforeVrToggle = sent.find((m) => m[1] === 0x02);
assert.equal(poseBeforeVrToggle[18], 1);
activeSock.onmessage({ data: makeCtrlCmd(1, 2) });
assert.equal(arSession.ended, false);
sent = [];
const swappedFrame = {
  session: arSession,
  getPose: () => ({
    transform: { position: { x: 0.1, y: 1.3, z: -0.3 }, orientation: { x: 0, y: 0, z: 0, w: 1 } },
  }),
  getViewerPose: () => ({
    transform: { position: { x: 0, y: 1.5, z: 0 }, orientation: { x: 0, y: 0, z: 0, w: 1 } },
    views: [
      {
        eye: "right",
        transform: {
          position: { x: 0.032, y: 1.5, z: 0 },
          orientation: { x: 0, y: 0, z: 0, w: 1 },
          inverse: { matrix: new Float32Array(16) },
        },
        projectionMatrix: new Float32Array([1,0,0,0, 0,1,0,0, 0,0,-1,-1, 0,0,-0.1,0]),
      },
      {
        eye: "left",
        transform: {
          position: { x: -0.032, y: 1.5, z: 0 },
          orientation: { x: 0, y: 0, z: 0, w: 1 },
          inverse: { matrix: new Float32Array(16) },
        },
        projectionMatrix: new Float32Array([1,0,0,0, 0,1,0,0, 0,0,-1,-1, 0,0,-0.1,0]),
      },
    ],
  }),
};
arSession.inputSources = [
  {
    handedness: "right",
    gripSpace: {},
    targetRaySpace: {},
    gamepad: {
      buttons: [{ value: 1.7, pressed: true }, { value: -0.5, pressed: false }],
      axes: [0, 0, Number.NaN, 2.5],
    },
  },
];
arSession.rafCb(80, swappedFrame);
const poseAfterVrToggle = sent.find((m) => m[1] === 0x02);
assert.equal(poseAfterVrToggle[18], 0);
const poseDv = new DataView(poseAfterVrToggle.buffer, poseAfterVrToggle.byteOffset, poseAfterVrToggle.byteLength);
assert.ok(Math.abs(poseDv.getFloat32(47, true) - (-0.032)) < 1e-5, "eye 0 must match eye==='left'");
assert.ok(Math.abs(poseDv.getFloat32(91, true) - 0.032) < 1e-5, "eye 1 must match eye==='right'");
assert.equal(poseDv.getFloat32(267, true), 1.0, "right trigger must clamp to [0,1]");
assert.equal(poseDv.getFloat32(271, true), 0.0, "right grip must clamp to [0,1]");
assert.equal(poseDv.getFloat32(275, true), 0.0, "NaN thumbstick X must sanitize to 0");
assert.equal(poseDv.getFloat32(279, true), 1.0, "thumbstick Y must clamp to [-1,1]");

const disposedBeforeWsClose = glState.disposed;
activeSock.onclose();
assert.equal(arSession.onvisibilitychange, null);
assert.equal(arSession.onend, null);
assert.ok(glState.disposed > disposedBeforeWsClose);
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
    let gl_src = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("receiver/gl.js"),
    )
    .unwrap();
    assert!(
        !gl_src.contains("fragColor = vec4(0.0);"),
        "REPROJ_FS must preserve opaque alpha=1.0 for VR borders inside immersive-ar"
    );
    assert_eq!(
        gl_src
            .matches("vec4(0.0, 0.0, 0.0, uPassthrough == 0 ? 1.0 : 0.0)")
            .count(),
        2
    );
}
