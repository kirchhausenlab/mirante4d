import {
  MSG_PAIR_RESP, MSG_STEREO_FRAME, MSG_MENU_TEX, MSG_SCENE_OVERLAY, MSG_CTRL_CMD,
  H264_CODEC, H264_CODEC_CANDIDATES, HEVC_CODEC, HEVC_CODEC_CANDIDATES, encodePairRequest,
  encodePoseInput, encodeFrameAck, encodeRequestIdr, encodeSessionEvent, decodeServerMessage,
  FramePipelineDecoder,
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

let ws = null, connectSeq = 0, generation = 0, xrSession = null, xrRefSpace = null, isArMode = false;
let xrSessionMode = null, pairedCaps = { h264: false, hevc: false, ar: false, h264Codec: null, hevcCodec: null };
let startingXr = false, xrHidden = false;
let renderer = null, overlay = null, poseSeq = 0, refResetSeq = 0;
let shownFrameSeq = 0, shownTimepoint = 0, shownPlacementSeq = 0, shownMenuSeq = 0, ackDirty = false;

const sendWs = (buf) => { if (ws && ws.readyState === WebSocket.OPEN && generation) ws.send(buf); };
const setStatus = (t) => { statusEl.textContent = t; };

function disposeRenderer() {
  if (renderer) {
    const old = renderer;
    renderer = null;
    old.dispose();
  }
}

function teardownXrSession() {
  isArMode = false;
  xrSessionMode = null;
  xrHidden = false;
  xrRefSpace = null;
  if (xrSession) {
    const s = xrSession;
    xrSession = null;
    s.onend = null;
    s.onvisibilitychange = null;
    s.end().catch(() => {});
  }
  disposeRenderer();
}

function resetSessionTracking() {
  shownFrameSeq = 0;
  shownTimepoint = 0;
  shownPlacementSeq = 0;
  shownMenuSeq = 0;
  ackDirty = false;
  overlay = null;
  decoder.resetSession();
}

const decoder = new FramePipelineDecoder(
  (frame) => {
    if (frame.meta.frameSeq <= shownFrameSeq) return;
    if (renderer) renderer.uploadStereo(frame);
    shownFrameSeq = frame.meta.frameSeq;
    shownTimepoint = frame.meta.timepoint;
    shownPlacementSeq = frame.meta.placementSeq;
    ackDirty = true;
  },
  (menu) => {
    if (menu.seq <= shownMenuSeq) return;
    if (renderer) renderer.uploadMenu(menu);
    shownMenuSeq = menu.seq;
    ackDirty = true;
  },
  (reason) => sendWs(encodeRequestIdr(generation, reason))
);

async function detectCaps() {
  let h264 = false, h264Codec = null, hevc = false, hevcCodec = null, ar = false;
  if (typeof VideoDecoder !== "undefined" && VideoDecoder.isConfigSupported) {
    for (const candidate of H264_CODEC_CANDIDATES) {
      try {
        if ((await VideoDecoder.isConfigSupported({ codec: candidate, optimizeForLatency: true, hardwareAcceleration: "prefer-hardware" })).supported) {
          h264 = true;
          h264Codec = candidate;
          break;
        }
      } catch (_) {}
    }
    for (const candidate of HEVC_CODEC_CANDIDATES) {
      try {
        if ((await VideoDecoder.isConfigSupported({ codec: candidate, optimizeForLatency: true, hardwareAcceleration: "prefer-hardware" })).supported) {
          hevc = true;
          hevcCodec = candidate;
          break;
        }
      } catch (_) {}
    }
  }
  if (navigator.xr && navigator.xr.isSessionSupported) {
    try { ar = await navigator.xr.isSessionSupported("immersive-ar"); } catch (_) {}
  }
  return { h264, h264Codec, hevc, hevcCodec, ar };
}

async function connectWs() {
  const pin = pinInput.value.trim();
  if (pin.length !== 6) { setStatus("Enter the 6-digit PIN."); return; }
  const attempt = ++connectSeq;
  if (ws) {
    const prev = ws;
    ws = null;
    prev.onopen = null;
    prev.onmessage = null;
    prev.onerror = null;
    prev.onclose = null;
    try { prev.close(); } catch (_) {}
  }
  generation = 0;
  enterVrBtn.disabled = true;
  enterArBtn.disabled = true;
  resetSessionTracking();
  teardownXrSession();

  const caps = await detectCaps();
  if (attempt !== connectSeq) return;
  pairedCaps = caps;
  decoder.setH264Codec(caps.h264Codec || H264_CODEC);
  decoder.setHevcCodec(caps.hevcCodec || HEVC_CODEC);
  setStatus("Connecting...");
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  const sock = new WebSocket(`${proto}//${location.host}/ws`);
  ws = sock;
  sock.binaryType = "arraybuffer";
  sock.onopen = () => {
    if (ws !== sock) return;
    sock.send(encodePairRequest(pin, caps));
  };
  sock.onerror = () => {
    if (ws !== sock) return;
    setStatus("Connection error. Verify TLS certificate and LAN.");
  };
  sock.onclose = () => {
    if (ws !== sock) return;
    ws = null;
    generation = 0;
    enterVrBtn.disabled = true;
    enterArBtn.disabled = true;
    resetSessionTracking();
    teardownXrSession();
    setStatus("Disconnected.");
  };
  sock.onmessage = (ev) => {
    if (ws !== sock) return;
    const msg = decodeServerMessage(ev.data);
    if (!msg) return;
    if (msg.tag === MSG_PAIR_RESP) {
      if (msg.accepted) {
        generation = msg.generation;
        poseSeq = 0;
        resetSessionTracking();
        enterVrBtn.disabled = false;
        enterArBtn.disabled = !caps.ar;
        setStatus("Paired! Ready to enter VR.");
      } else {
        generation = 0;
        setStatus("PIN rejected.");
      }
      return;
    }
    if (!generation || msg.generation !== generation) return;
    if (msg.tag === MSG_STEREO_FRAME) decoder.submitStereo(msg);
    else if (msg.tag === MSG_MENU_TEX) decoder.submitMenu(msg);
    else if (msg.tag === MSG_SCENE_OVERLAY) overlay = msg;
    else if (msg.tag === MSG_CTRL_CMD) {
      if (msg.kind === 1) {
        if (!pairedCaps.ar) return;
        if (xrSession && xrSessionMode === "immersive-ar") {
          isArMode = true;
        } else if (xrSession) {
          setStatus("Exit VR and tap Enter Passthrough AR to switch mode.");
          sendWs(encodeSessionEvent(generation, 1));
        } else {
          setStatus("Tap Enter Passthrough AR to enter AR mode.");
        }
      } else if (msg.kind === 2) {
        if (xrSession) {
          isArMode = false;
        } else {
          setStatus("Tap Enter VR to enter VR mode.");
        }
      } else if (msg.kind === 3 && xrSession) {
        xrSession.end().catch(() => {});
      }
    }
  };
}

function extractFrustum(p) {
  return {
    tanLeft: (p[8] - 1) / p[0], tanRight: (p[8] + 1) / p[0],
    tanBottom: (p[9] - 1) / p[5], tanTop: (p[9] + 1) / p[5],
  };
}

const clampFinite = (v, lo, hi) => (Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : 0);
const allFinite = (arr) => arr.every(Number.isFinite);

function readHand(frame, refSpace, handedness) {
  for (const src of frame.session.inputSources) {
    if (src.handedness !== handedness) continue;
    const gPose = src.gripSpace ? frame.getPose(src.gripSpace, refSpace) : null;
    const aPose = src.targetRaySpace ? frame.getPose(src.targetRaySpace, refSpace) : null;
    if (!gPose && !aPose) continue;
    const gp = (gPose || aPose).transform, ap = (aPose || gPose).transform;
    const gripPos = [gp.position.x, gp.position.y, gp.position.z];
    const gripRot = [gp.orientation.x, gp.orientation.y, gp.orientation.z, gp.orientation.w];
    const aimPos = [ap.position.x, ap.position.y, ap.position.z];
    const aimRot = [ap.orientation.x, ap.orientation.y, ap.orientation.z, ap.orientation.w];
    if (!allFinite(gripPos) || !allFinite(gripRot) || !allFinite(aimPos) || !allFinite(aimRot)) continue;
    const btns = src.gamepad ? src.gamepad.buttons : [];
    const axes = src.gamepad ? src.gamepad.axes : [];
    const trigger = clampFinite(btns[0] ? btns[0].value : 0, 0, 1);
    const grip = clampFinite(btns[1] ? btns[1].value : 0, 0, 1);
    let buttons = 0;
    if (trigger > 0.5 || btns[0]?.pressed) buttons |= 1;
    if (grip > 0.5 || btns[1]?.pressed) buttons |= 2;
    if (btns[4]?.pressed) buttons |= 4;
    if (btns[5]?.pressed) buttons |= 8;
    if (btns[3]?.pressed) buttons |= 16;
    if (handedness === "left" && (btns[4]?.pressed || btns[5]?.pressed)) buttons |= 32;
    const sx = clampFinite(axes.length >= 4 ? axes[2] : (axes[0] || 0), -1, 1);
    const sy = clampFinite(axes.length >= 4 ? axes[3] : (axes[1] || 0), -1, 1);
    return {
      connected: true,
      gripPos,
      gripRot,
      aimPos,
      aimRot,
      trigger, grip, thumbstick: [sx, sy], buttons,
    };
  }
  return {
    connected: false, gripPos: [0, 0, 0], gripRot: [0, 0, 0, 1],
    aimPos: [0, 0, 0], aimRot: [0, 0, 0, 1], trigger: 0, grip: 0, thumbstick: [0, 0], buttons: 0,
  };
}

async function startXrSession(wantAr) {
  if (!navigator.xr) { setStatus("WebXR unavailable in this browser."); return; }
  if (startingXr) throw new Error("XR session transition already in progress");
  const startWs = ws;
  const startGen = generation;
  if (!startWs || startWs.readyState !== WebSocket.OPEN || !startGen) {
    throw new Error("Not paired with host");
  }
  const ensurePaired = (activeSession) => {
    if (ws !== startWs || generation !== startGen || !generation) {
      throw new Error("Disconnected during XR startup");
    }
    if (activeSession && xrSession !== activeSession) {
      throw new Error("XR session superseded during startup");
    }
  };
  startingXr = true;
  let session = null;
  let createdRenderer = null;
  try {
    if (xrSession) { try { await xrSession.end(); } catch (_) {} }
    ensurePaired(null);
    let actualMode = wantAr ? "immersive-ar" : "immersive-vr";
    if (!wantAr && pairedCaps.ar) {
      try {
        session = await navigator.xr.requestSession("immersive-ar", { optionalFeatures: ["local-floor"] });
        actualMode = "immersive-ar";
      } catch (_) {
        ensurePaired(null);
        session = await navigator.xr.requestSession("immersive-vr", { optionalFeatures: ["local-floor"] });
        actualMode = "immersive-vr";
      }
    } else {
      session = await navigator.xr.requestSession(actualMode, { optionalFeatures: ["local-floor"] });
    }
    ensurePaired(null);
    xrSessionMode = actualMode;
    isArMode = wantAr && actualMode === "immersive-ar";
    xrHidden = false;
    xrSession = session;
    session.onend = () => {
      if (xrSession === session) {
        xrSession = null;
        xrRefSpace = null;
        xrSessionMode = null;
        xrHidden = false;
        isArMode = false;
        disposeRenderer();
        sendWs(encodeSessionEvent(generation, 5));
      }
    };
    const gl = canvas.getContext("webgl2", { xrCompatible: true, alpha: true, antialias: false });
    if (!gl) throw new Error("WebGL2 unavailable");
    await gl.makeXRCompatible();
    ensurePaired(session);
    disposeRenderer();
    createdRenderer = new XrGlRenderer(gl);
    renderer = createdRenderer;
    resetSessionTracking();
    session.updateRenderState({ baseLayer: new XRWebGLLayer(session, gl) });
    try {
      xrRefSpace = await session.requestReferenceSpace("local-floor");
    } catch (_) {
      ensurePaired(session);
      xrRefSpace = await session.requestReferenceSpace("local");
    }
    ensurePaired(session);
    xrRefSpace.onreset = () => { refResetSeq += 1; };
    sendWs(encodeSessionEvent(generation, isArMode ? 2 : 1));
    session.onvisibilitychange = () => {
      if (xrSession !== session) return;
      if (session.visibilityState !== "visible") {
        if (!xrHidden) {
          xrHidden = true;
          sendWs(encodeSessionEvent(generation, 3));
        }
      } else if (xrHidden) {
        xrHidden = false;
        sendWs(encodeSessionEvent(generation, 4));
      }
    };
    if (session.visibilityState && session.visibilityState !== "visible") {
      xrHidden = true;
      sendWs(encodeSessionEvent(generation, 3));
    }
    session.requestAnimationFrame(onXrFrame);
  } catch (err) {
    if (createdRenderer) {
      createdRenderer.dispose();
      if (renderer === createdRenderer) renderer = null;
    }
    if (session) {
      if (xrSession === session) {
        xrSession = null;
        xrRefSpace = null;
        xrSessionMode = null;
        xrHidden = false;
        isArMode = false;
      }
      session.onend = null;
      session.onvisibilitychange = null;
      try { await session.end(); } catch (_) {}
    }
    throw err;
  } finally {
    startingXr = false;
  }
}

function flushAckIfDirty() {
  if (ackDirty) {
    ackDirty = false;
    sendWs(encodeFrameAck(generation, shownFrameSeq, shownTimepoint, shownPlacementSeq, shownMenuSeq));
  }
}

function onXrFrame(timeMs, frame) {
  const session = frame.session;
  if (xrSession !== session || !renderer) return;
  session.requestAnimationFrame(onXrFrame);
  decoder.checkWatchdog();
  if (xrHidden) {
    flushAckIfDirty();
    return;
  }
  const pose = xrRefSpace ? frame.getViewerPose(xrRefSpace) : null;
  if (!pose || pose.views.length < 2) {
    flushAckIfDirty();
    return;
  }
  const leftView = pose.views.find((v) => v.eye === "left") || pose.views[0];
  const rightView = pose.views.find((v) => v.eye === "right") || pose.views[1];
  const orderedViews = [leftView, rightView];
  const hands = [readHand(frame, xrRefSpace, "left"), readHand(frame, xrRefSpace, "right")];
  const eyes = orderedViews.map((v) => {
    const t = v.transform;
    return {
      pos: [t.position.x, t.position.y, t.position.z],
      rot: [t.orientation.x, t.orientation.y, t.orientation.z, t.orientation.w],
      ...extractFrustum(v.projectionMatrix),
    };
  });
  const ht = pose.transform;
  const headPos = [ht.position.x, ht.position.y, ht.position.z];
  const headRot = [ht.orientation.x, ht.orientation.y, ht.orientation.z, ht.orientation.w];
  if (
    allFinite(headPos) &&
    allFinite(headRot) &&
    eyes.every((e) => allFinite(e.pos) && allFinite(e.rot) && allFinite([e.tanLeft, e.tanRight, e.tanBottom, e.tanTop]))
  ) {
    sendWs(encodePoseInput({
      generation, poseSeq: ++poseSeq, timestampUs: Math.max(0, timeMs * 1000), modeAr: isArMode,
      headPos,
      headRot,
      eyes, hands, referenceResetSeq: refResetSeq,
    }));
  }

  const gl = renderer.gl, layer = session.renderState.baseLayer;
  gl.bindFramebuffer(gl.FRAMEBUFFER, layer.framebuffer);
  gl.clearColor(0, 0, 0, isArMode ? 0 : 1);
  gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
  for (let i = 0; i < 2; i++) {
    const v = orderedViews[i], vp = layer.getViewport(v);
    gl.viewport(vp.x, vp.y, vp.width, vp.height);
    renderer.renderEye(i, eyes[i], v.transform.inverse.matrix, v.projectionMatrix, hands, overlay, isArMode);
  }
  flushAckIfDirty();
}

connectBtn.onclick = () => connectWs();
enterVrBtn.onclick = () => startXrSession(false).catch((e) => setStatus(`VR failed: ${e.message || e}`));
enterArBtn.onclick = () => startXrSession(true).catch((e) => setStatus(`AR failed: ${e.message || e}`));
if (pinInput.value.length === 6) connectWs();
