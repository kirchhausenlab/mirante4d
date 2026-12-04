import {
  MSG_PAIR_RESP, MSG_STEREO_FRAME, MSG_MENU_TEX, MSG_SCENE_OVERLAY, MSG_CTRL_CMD,
  H264_CODEC, HEVC_CODEC, encodePairRequest, encodePoseInput, encodeFrameAck,
  encodeRequestIdr, encodeSessionEvent, decodeServerMessage, FramePipelineDecoder,
} from "/decode.js";
import { XrGlRenderer } from "/gl.js";

const pinInput = document.getElementById("pin");
const connectBtn = document.getElementById("connectBtn");
const enterVrBtn = document.getElementById("enterVrBtn");
const enterArBtn = document.getElementById("enterArBtn");
const statusEl = document.getElementById("status");
const canvas = document.getElementById("xrCanvas");

const params = new URLSearchParams(location.search);
if (params.get("pin")) pinInput.value = params.get("pin").slice(0, 6);

let ws = null, generation = 0, xrSession = null, xrRefSpace = null, isArMode = false;
let renderer = null, overlay = null, poseSeq = 0, refResetSeq = 0;
let shownFrameSeq = 0, shownTimepoint = 0, shownPlacementSeq = 0, shownMenuSeq = 0, ackDirty = false;

const sendWs = (buf) => { if (ws && ws.readyState === WebSocket.OPEN && generation) ws.send(buf); };
const setStatus = (t) => { statusEl.textContent = t; };

const decoder = new FramePipelineDecoder(
  (frame) => {
    if (renderer) renderer.uploadStereo(frame);
    shownFrameSeq = frame.meta.frameSeq;
    shownTimepoint = frame.meta.timepoint;
    shownPlacementSeq = frame.meta.placementSeq;
    ackDirty = true;
  },
  (menu) => {
    if (renderer) renderer.uploadMenu(menu);
    shownMenuSeq = menu.seq;
    ackDirty = true;
  },
  (reason) => sendWs(encodeRequestIdr(generation, reason))
);

async function detectCaps() {
  let h264 = false, hevc = false, ar = false;
  if (typeof VideoDecoder !== "undefined" && VideoDecoder.isConfigSupported) {
    try { h264 = (await VideoDecoder.isConfigSupported({ codec: H264_CODEC, optimizeForLatency: true })).supported; } catch (_) {}
    try { hevc = (await VideoDecoder.isConfigSupported({ codec: HEVC_CODEC, optimizeForLatency: true })).supported; } catch (_) {}
  }
  if (navigator.xr && navigator.xr.isSessionSupported) {
    try { ar = await navigator.xr.isSessionSupported("immersive-ar"); } catch (_) {}
  }
  return { h264, hevc, ar };
}

async function connectWs() {
  const pin = pinInput.value.trim();
  if (pin.length !== 6) { setStatus("Enter the 6-digit PIN."); return; }
  const caps = await detectCaps();
  setStatus("Connecting...");
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  ws = new WebSocket(`${proto}//${location.host}/ws`);
  ws.binaryType = "arraybuffer";
  ws.onopen = () => ws.send(encodePairRequest(pin, caps));
  ws.onerror = () => setStatus("Connection error. Verify TLS certificate and LAN.");
  ws.onclose = () => {
    generation = 0; enterVrBtn.disabled = true; enterArBtn.disabled = true;
    setStatus("Disconnected.");
  };
  ws.onmessage = (ev) => {
    const msg = decodeServerMessage(ev.data);
    if (!msg) return;
    if (msg.tag === MSG_PAIR_RESP) {
      if (msg.accepted) {
        generation = msg.generation;
        enterVrBtn.disabled = false; enterArBtn.disabled = !caps.ar;
        setStatus("Paired! Ready to enter VR.");
      } else setStatus("PIN rejected.");
    } else if (msg.tag === MSG_STEREO_FRAME) decoder.submitStereo(msg);
    else if (msg.tag === MSG_MENU_TEX) decoder.submitMenu(msg);
    else if (msg.tag === MSG_SCENE_OVERLAY) overlay = msg;
    else if (msg.tag === MSG_CTRL_CMD) {
      if (msg.kind === 1 && !isArMode) requestModeSwitch("immersive-ar");
      else if (msg.kind === 2 && isArMode) requestModeSwitch("immersive-vr");
      else if (msg.kind === 3 && xrSession) xrSession.end();
    }
  };
}

async function requestModeSwitch(mode) {
  if (!navigator.xr) return;
  const label = mode === "immersive-ar" ? "Passthrough AR" : "VR";
  if (xrSession) { try { await xrSession.end(); } catch (_) {} }
  try {
    await startXrSession(mode);
  } catch (_) {
    setStatus(`Tap Enter ${label} to switch mode (pairing preserved).`);
  }
}

function extractFrustum(p) {
  return {
    tanLeft: (p[8] - 1) / p[0], tanRight: (p[8] + 1) / p[0],
    tanBottom: (p[9] - 1) / p[5], tanTop: (p[9] + 1) / p[5],
  };
}

function readHand(frame, refSpace, handedness) {
  for (const src of frame.session.inputSources) {
    if (src.handedness !== handedness) continue;
    const gPose = src.gripSpace ? frame.getPose(src.gripSpace, refSpace) : null;
    const aPose = src.targetRaySpace ? frame.getPose(src.targetRaySpace, refSpace) : null;
    if (!gPose && !aPose) continue;
    const gp = (gPose || aPose).transform, ap = (aPose || gPose).transform;
    const btns = src.gamepad ? src.gamepad.buttons : [];
    const axes = src.gamepad ? src.gamepad.axes : [];
    const trigger = btns[0] ? btns[0].value : 0;
    const grip = btns[1] ? btns[1].value : 0;
    let buttons = 0;
    if (trigger > 0.5 || btns[0]?.pressed) buttons |= 1;
    if (grip > 0.5 || btns[1]?.pressed) buttons |= 2;
    if (btns[4]?.pressed) buttons |= 4;
    if (btns[5]?.pressed) buttons |= 8;
    if (btns[3]?.pressed) buttons |= 16;
    if (handedness === "left" && (btns[4]?.pressed || btns[5]?.pressed)) buttons |= 32;
    const sx = axes.length >= 4 ? axes[2] : (axes[0] || 0);
    const sy = axes.length >= 4 ? axes[3] : (axes[1] || 0);
    return {
      connected: true,
      gripPos: [gp.position.x, gp.position.y, gp.position.z],
      gripRot: [gp.orientation.x, gp.orientation.y, gp.orientation.z, gp.orientation.w],
      aimPos: [ap.position.x, ap.position.y, ap.position.z],
      aimRot: [ap.orientation.x, ap.orientation.y, ap.orientation.z, ap.orientation.w],
      trigger, grip, thumbstick: [sx, sy], buttons,
    };
  }
  return {
    connected: false, gripPos: [0, 0, 0], gripRot: [0, 0, 0, 1],
    aimPos: [0, 0, 0], aimRot: [0, 0, 0, 1], trigger: 0, grip: 0, thumbstick: [0, 0], buttons: 0,
  };
}

async function startXrSession(mode) {
  if (!navigator.xr) { setStatus("WebXR unavailable in this browser."); return; }
  if (xrSession) { try { await xrSession.end(); } catch (_) {} }
  const session = await navigator.xr.requestSession(mode, { optionalFeatures: ["local-floor"] });
  isArMode = mode === "immersive-ar";
  xrSession = session;
  const gl = canvas.getContext("webgl2", { xrCompatible: true, alpha: true, antialias: false });
  await gl.makeXRCompatible();
  if (renderer) renderer.dispose();
  renderer = new XrGlRenderer(gl);
  decoder.resetDecoder();
  session.updateRenderState({ baseLayer: new XRWebGLLayer(session, gl) });
  xrRefSpace = await session.requestReferenceSpace("local-floor");
  xrRefSpace.onreset = () => { refResetSeq += 1; };
  sendWs(encodeSessionEvent(generation, isArMode ? 2 : 1));
  session.onend = () => {
    if (xrSession === session) {
      xrSession = null;
      sendWs(encodeSessionEvent(generation, 5));
    }
  };
  session.requestAnimationFrame(onXrFrame);
}

function onXrFrame(timeMs, frame) {
  const session = frame.session;
  session.requestAnimationFrame(onXrFrame);
  const pose = frame.getViewerPose(xrRefSpace);
  if (!pose || pose.views.length < 2) return;
  decoder.checkWatchdog();
  const hands = [readHand(frame, xrRefSpace, "left"), readHand(frame, xrRefSpace, "right")];
  const eyes = [0, 1].map((i) => {
    const v = pose.views[i], t = v.transform;
    return {
      pos: [t.position.x, t.position.y, t.position.z],
      rot: [t.orientation.x, t.orientation.y, t.orientation.z, t.orientation.w],
      ...extractFrustum(v.projectionMatrix),
    };
  });
  const ht = pose.transform;
  sendWs(encodePoseInput({
    generation, poseSeq: ++poseSeq, timestampUs: timeMs * 1000, modeAr: isArMode,
    headPos: [ht.position.x, ht.position.y, ht.position.z],
    headRot: [ht.orientation.x, ht.orientation.y, ht.orientation.z, ht.orientation.w],
    eyes, hands, referenceResetSeq: refResetSeq,
  }));

  const gl = renderer.gl, layer = session.renderState.baseLayer;
  gl.bindFramebuffer(gl.FRAMEBUFFER, layer.framebuffer);
  gl.clearColor(0, 0, 0, isArMode ? 0 : 1);
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
  for (let i = 0; i < 2; i++) {
    const v = pose.views[i], vp = layer.getViewport(v);
    gl.viewport(vp.x, vp.y, vp.width, vp.height);
    renderer.renderEye(i, eyes[i], v.transform.inverse.matrix, v.projectionMatrix, hands, overlay, isArMode);
  }
  if (ackDirty) {
    ackDirty = false;
    sendWs(encodeFrameAck(generation, shownFrameSeq, shownTimepoint, shownPlacementSeq, shownMenuSeq));
  }
}

connectBtn.onclick = () => connectWs();
enterVrBtn.onclick = () => startXrSession("immersive-vr").catch((e) => setStatus(`VR failed: ${e.message || e}`));
enterArBtn.onclick = () => startXrSession("immersive-ar").catch((e) => setStatus(`AR failed: ${e.message || e}`));
if (pinInput.value.length === 6) connectWs();
