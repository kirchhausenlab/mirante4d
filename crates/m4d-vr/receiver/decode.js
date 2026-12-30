export const PROTO_VER = 1;
export const MSG_PAIR_REQ = 0x01, MSG_POSE_INPUT = 0x02, MSG_FRAME_ACK = 0x03;
export const MSG_REQUEST_IDR = 0x04, MSG_SESSION_EVENT = 0x05;
export const MSG_PAIR_RESP = 0x81, MSG_STEREO_FRAME = 0x82, MSG_MENU_TEX = 0x83;
export const MSG_SCENE_OVERLAY = 0x84, MSG_CTRL_CMD = 0x85;
export const CODEC_ZSTD_RGBA8 = 0, CODEC_H264 = 1, CODEC_HEVC = 2;
export const H264_CODEC = "avc1.640034";
export const H264_CODEC_CANDIDATES = [
  "avc1.640034",
  "avc1.640033",
  "avc1.640032",
  "avc1.64002a",
  "avc1.4d4033",
  "avc1.4d402a",
  "avc1.42e02a",
];
export const HEVC_CODEC = "hvc1.1.6.L153.90";
export const HEVC_CODEC_CANDIDATES = [
  "hvc1.1.6.L156.90",
  "hvc1.1.6.L153.90",
  "hvc1.1.6.L150.90",
  "hvc1.1.6.L123.90",
  "hvc1.1.6.L120.90",
];
export const IDR_REASON_DECODE_ERROR = 1;
export const IDR_REASON_WATCHDOG = 2;
export const IDR_REASON_AWAITING_KEY = 3;
export const IDR_REASON_CODEC_FALLBACK = 4;

export function encodePairRequest(pin, caps) {
  const buf = new ArrayBuffer(9);
  const u8 = new Uint8Array(buf);
  u8[0] = PROTO_VER; u8[1] = MSG_PAIR_REQ;
  for (let i = 0; i < 6; i++) u8[2 + i] = pin.charCodeAt(i) || 48;
  u8[8] = (caps.h264 ? 1 : 0) | (caps.hevc ? 2 : 0) | (caps.ar ? 4 : 0);
  return buf;
}

export function encodeFrameAck(gen, frameSeq, shownT, shownPlace, menuSeq) {
  const buf = new ArrayBuffer(22), dv = new DataView(buf);
  dv.setUint8(0, PROTO_VER); dv.setUint8(1, MSG_FRAME_ACK);
  dv.setUint32(2, gen, true); dv.setUint32(6, frameSeq, true);
  dv.setUint32(10, shownT, true); dv.setUint32(14, shownPlace, true);
  dv.setUint32(18, menuSeq, true);
  return buf;
}

export function encodeRequestIdr(gen, reason) {
  const buf = new ArrayBuffer(7), dv = new DataView(buf);
  dv.setUint8(0, PROTO_VER); dv.setUint8(1, MSG_REQUEST_IDR);
  dv.setUint32(2, gen, true); dv.setUint8(6, reason);
  return buf;
}

export function encodeSessionEvent(gen, kind) {
  const buf = new ArrayBuffer(7), dv = new DataView(buf);
  dv.setUint8(0, PROTO_VER); dv.setUint8(1, MSG_SESSION_EVENT);
  dv.setUint32(2, gen, true); dv.setUint8(6, kind);
  return buf;
}

export function encodePoseInput(p) {
  const buf = new ArrayBuffer(289), dv = new DataView(buf);
  let o = 0;
  const f32 = (v) => { dv.setFloat32(o, v, true); o += 4; };
  dv.setUint8(o++, PROTO_VER); dv.setUint8(o++, MSG_POSE_INPUT);
  dv.setUint32(o, p.generation, true); o += 4;
  dv.setUint32(o, p.poseSeq, true); o += 4;
  const tsUs = Number.isFinite(p.timestampUs) && p.timestampUs > 0 ? Math.floor(p.timestampUs) : 0;
  dv.setBigUint64(o, BigInt(tsUs), true); o += 8;
  dv.setUint8(o++, p.modeAr ? 1 : 0);
  p.headPos.forEach(f32); p.headRot.forEach(f32);
  for (const eye of p.eyes) {
    eye.pos.forEach(f32); eye.rot.forEach(f32);
    f32(eye.tanLeft); f32(eye.tanRight); f32(eye.tanBottom); f32(eye.tanTop);
  }
  for (const hand of p.hands) {
    dv.setUint8(o++, hand.connected ? 1 : 0);
    hand.gripPos.forEach(f32); hand.gripRot.forEach(f32);
    hand.aimPos.forEach(f32); hand.aimRot.forEach(f32);
    f32(hand.trigger); f32(hand.grip); f32(hand.thumbstick[0]); f32(hand.thumbstick[1]);
    dv.setUint16(o, hand.buttons, true); o += 2;
  }
  dv.setUint32(o, p.referenceResetSeq, true);
  return buf;
}

const fArr = (dv, o, n) => Array.from({ length: n }, (_, i) => dv.getFloat32(o + i * 4, true));

function readEye(dv, o) {
  return {
    eye: {
      pos: fArr(dv, o, 3), rot: fArr(dv, o + 12, 4),
      tanLeft: dv.getFloat32(o + 28, true), tanRight: dv.getFloat32(o + 32, true),
      tanBottom: dv.getFloat32(o + 36, true), tanTop: dv.getFloat32(o + 40, true),
    },
    next: o + 44,
  };
}

function readIndicator(dv, o) {
  return {
    sphere: {
      visible: dv.getUint8(o) !== 0, pos: fArr(dv, o + 1, 3),
      radius: dv.getFloat32(o + 13, true), color: fArr(dv, o + 17, 4),
    },
    next: o + 33,
  };
}

export function decodeServerMessage(buf) {
  if (!(buf instanceof ArrayBuffer) || buf.byteLength < 2) return null;
  const dv = new DataView(buf);
  if (dv.getUint8(0) !== PROTO_VER) return null;
  const tag = dv.getUint8(1);
  if (tag === MSG_PAIR_RESP) {
    if (buf.byteLength < 11) return null;
    const len = dv.getUint32(7, true);
    if (len > buf.byteLength - 11) return null;
    return {
      tag, accepted: dv.getUint8(2) !== 0, generation: dv.getUint32(3, true),
      configJson: new TextDecoder().decode(new Uint8Array(buf, 11, len)),
    };
  }
  if (tag === MSG_STEREO_FRAME) {
    if (buf.byteLength < 144) return null;
    let o = 2;
    const u32 = () => { const v = dv.getUint32(o, true); o += 4; return v; };
    const u16 = () => { const v = dv.getUint16(o, true); o += 2; return v; };
    const f32 = () => { const v = dv.getFloat32(o, true); o += 4; return v; };
    const generation = u32(), frameSeq = u32(), timepoint = u32(), placementSeq = u32();
    const codec = dv.getUint8(o++), flags = dv.getUint8(o++);
    const eyeWidth = u16(), eyeHeight = u16();
    const fovStrength = f32(), fovOverscan = f32();
    const fovCenters = [[f32(), f32()], [f32(), f32()]];
    const e0 = readEye(dv, o); o = e0.next;
    const e1 = readEye(dv, o); o = e1.next;
    const videoLen = u32(), alphaLen = u32();
    if (videoLen > buf.byteLength - o || alphaLen > buf.byteLength - o - videoLen) return null;
    return {
      tag, generation, frameSeq, timepoint, placementSeq, codec, flags,
      eyeWidth, eyeHeight, fovStrength, fovOverscan, fovCenters,
      sourceEyes: [e0.eye, e1.eye],
      videoPayload: buf.slice(o, o + videoLen),
      alphaPayload: alphaLen > 0 ? buf.slice(o + videoLen, o + videoLen + alphaLen) : null,
    };
  }
  if (tag === MSG_MENU_TEX) {
    if (buf.byteLength < 18) return null;
    const len = dv.getUint32(14, true);
    if (len > buf.byteLength - 18) return null;
    return {
      tag, generation: dv.getUint32(2, true), menuSeq: dv.getUint32(6, true),
      width: dv.getUint16(10, true), height: dv.getUint16(12, true),
      payload: buf.slice(18, 18 + len),
    };
  }
  if (tag === MSG_SCENE_OVERLAY) {
    if (buf.byteLength < 201) return null;
    let o = 2;
    const generation = dv.getUint32(o, true); o += 4;
    const menuVisible = dv.getUint8(o++) !== 0;
    const menuPos = fArr(dv, o, 3); o += 12;
    const menuRot = fArr(dv, o, 4); o += 16;
    const menuSize = fArr(dv, o, 2); o += 8;
    const laserActive = dv.getUint8(o++) !== 0;
    const laserOrigin = fArr(dv, o, 3); o += 12;
    const laserHit = fArr(dv, o, 3); o += 12;
    const laserHitValid = dv.getUint8(o++) !== 0;
    const l = readIndicator(dv, o); o = l.next;
    const r = readIndicator(dv, o); o = r.next;
    const lbl = readIndicator(dv, o); o = lbl.next;
    const ceil = readIndicator(dv, o);
    return {
      tag, generation, menuVisible, menuPos, menuRot, menuSize,
      laserActive, laserOrigin, laserHit, laserHitValid,
      leftIndicator: l.sphere, rightIndicator: r.sphere,
      labelIndicator: lbl.sphere, ceilingLight: ceil.sphere,
    };
  }
  if (tag === MSG_CTRL_CMD) {
    if (buf.byteLength < 7) return null;
    return { tag, generation: dv.getUint32(2, true), kind: dv.getUint8(6) };
  }
  return null;
}

export class FramePipelineDecoder {
  constructor(onStereoReady, onMenuReady, onNeedIdr) {
    this.onStereoReady = onStereoReady;
    this.onMenuReady = onMenuReady;
    this.onNeedIdr = onNeedIdr;
    this.worker = new Worker("/zstd-worker.js");
    this.ring = new Map();
    this.alphaBySeq = new Map();
    this.pendingVideo = new Map();
    this.decoder = null;
    this.activeCodec = null;
    this.activeWidth = 0;
    this.activeHeight = 0;
    this.h264Codec = H264_CODEC;
    this.hevcCodec = HEVC_CODEC;
    this.consecutiveDecodeErrors = 0;
    this.errorCodec = null;
    this.awaitingKeyframe = true;
    this.awaitingOutput = false;
    this.lastSubmitMs = 0;
    this.lastIdrReqMs = -Infinity;
    this.videoEpoch = 1;
    this.menuEpoch = 1;
    this.lastEmittedSeq = 0;
    this.lastEmittedMenuSeq = 0;

    this.worker.onmessage = (ev) => {
      const m = ev.data;
      if (m.kind === "menu") {
        if (m.epoch !== this.menuEpoch || m.error) return;
        if (m.seq <= this.lastEmittedMenuSeq) return;
        this.lastEmittedMenuSeq = m.seq;
        this.onMenuReady({ seq: m.seq, width: m.width, height: m.height, rgba: new Uint8Array(m.data) });
        return;
      }
      if (m.epoch !== this.videoEpoch) return;
      if (m.error) {
        this.dropSeq(m.seq);
        return;
      }
      if (m.kind === "rgba") {
        const meta = this.ring.get(m.seq);
        if (!meta) return;
        meta.rgba = new Uint8Array(m.data);
        this.tryEmit(m.seq);
      } else if (m.kind === "alpha") {
        if (!this.ring.has(m.seq)) return;
        this.alphaBySeq.set(m.seq, new Uint8Array(m.data));
        this.tryEmit(m.seq);
      }
    };
  }

  setH264Codec(codec) {
    if (codec) this.h264Codec = codec;
  }

  setHevcCodec(codec) {
    if (codec) this.hevcCodec = codec;
  }

  reportDecodeFailure(codec, reason) {
    if (this.errorCodec !== codec) {
      this.errorCodec = codec;
      this.consecutiveDecodeErrors = 0;
    }
    this.consecutiveDecodeErrors += 1;
    if (this.consecutiveDecodeErrors >= 3) {
      this.consecutiveDecodeErrors = 0;
      this.requestIdrThrottled(IDR_REASON_CODEC_FALLBACK);
    } else {
      this.requestIdrThrottled(reason);
    }
  }

  requestIdrThrottled(reason) {
    const now = performance.now();
    if (reason === IDR_REASON_CODEC_FALLBACK || now - this.lastIdrReqMs >= 250) {
      this.lastIdrReqMs = now;
      this.onNeedIdr(reason);
    }
  }

  emitFrame(seq, meta, rgba, videoFrame, alpha) {
    if (seq <= this.lastEmittedSeq) {
      if (videoFrame) { try { videoFrame.close(); } catch (_) {} }
      return;
    }
    this.lastEmittedSeq = seq;
    for (const oldSeq of Array.from(this.ring.keys())) {
      if (oldSeq < seq) this.dropSeq(oldSeq);
    }
    for (const oldSeq of Array.from(this.alphaBySeq.keys())) {
      if (oldSeq < seq) this.alphaBySeq.delete(oldSeq);
    }
    for (const oldSeq of Array.from(this.pendingVideo.keys())) {
      if (oldSeq < seq) this.dropSeq(oldSeq);
    }
    this.awaitingOutput = this.decoder !== null && this.ring.size > 0;
    if (videoFrame) {
      this.consecutiveDecodeErrors = 0;
      this.errorCodec = null;
    }
    try {
      this.onStereoReady({ meta, rgba, videoFrame, alpha });
    } finally {
      if (videoFrame) { try { videoFrame.close(); } catch (_) {} }
    }
  }

  tryEmit(seq) {
    const meta = this.ring.get(seq);
    if (!meta) return;
    if (meta.hasAlpha && !this.alphaBySeq.has(seq)) return;
    const vf = this.pendingVideo.get(seq) || null;
    if (meta.codec === CODEC_ZSTD_RGBA8 && !meta.rgba) return;
    if (meta.codec !== CODEC_ZSTD_RGBA8 && !vf) return;
    const alpha = meta.hasAlpha ? this.alphaBySeq.get(seq) : null;
    this.ring.delete(seq);
    this.alphaBySeq.delete(seq);
    this.pendingVideo.delete(seq);
    this.emitFrame(seq, meta, meta.rgba, vf, alpha);
  }

  dropSeq(seq) {
    this.ring.delete(seq);
    this.alphaBySeq.delete(seq);
    const vf = this.pendingVideo.get(seq);
    if (vf) {
      this.pendingVideo.delete(seq);
      try { vf.close(); } catch (_) {}
    }
    this.awaitingOutput = this.decoder !== null && this.ring.size > 0;
  }

  closeVideoDecoder() {
    if (this.decoder) {
      const old = this.decoder;
      this.decoder = null;
      try { old.close(); } catch (_) {}
    }
    this.activeCodec = null;
    this.activeWidth = 0;
    this.activeHeight = 0;
    this.awaitingOutput = false;
    this.lastSubmitMs = 0;
  }

  ensureVideoDecoder(codec, width, height) {
    const codecStr = codec === CODEC_HEVC ? this.hevcCodec : this.h264Codec;
    if (this.decoder && this.activeCodec === codec && this.decoder.state === "configured") {
      if (this.activeWidth === width && this.activeHeight === height) return true;
      try {
        this.decoder.configure({
          codec: codecStr,
          codedWidth: width,
          codedHeight: height,
          optimizeForLatency: true,
          hardwareAcceleration: "prefer-hardware",
        });
        this.activeWidth = width;
        this.activeHeight = height;
        return true;
      } catch (_) {
        this.resetDecoder();
        this.reportDecodeFailure(codec, IDR_REASON_DECODE_ERROR);
        return false;
      }
    }
    this.resetDecoder();
    this.activeCodec = codec;
    this.awaitingKeyframe = true;
    try {
      const dec = new VideoDecoder({
        output: (frame) => {
          if (this.decoder !== dec) {
            try { frame.close(); } catch (_) {}
            return;
          }
          const seq = frame.timestamp;
          const meta = this.ring.get(seq);
          if (!meta) {
            try { frame.close(); } catch (_) {}
            return;
          }
          if (!meta.hasAlpha || this.alphaBySeq.has(seq)) {
            const alpha = meta.hasAlpha ? this.alphaBySeq.get(seq) : null;
            this.ring.delete(seq);
            this.alphaBySeq.delete(seq);
            this.emitFrame(seq, meta, null, frame, alpha);
          } else {
            while (this.pendingVideo.size >= 4) {
              this.dropSeq(this.pendingVideo.keys().next().value);
            }
            this.pendingVideo.set(seq, frame);
          }
        },
        error: () => {
          if (this.decoder !== dec) return;
          const failedCodec = this.activeCodec;
          this.resetDecoder();
          this.reportDecodeFailure(failedCodec, IDR_REASON_DECODE_ERROR);
        },
      });
      this.decoder = dec;
      dec.configure({
        codec: codecStr,
        codedWidth: width,
        codedHeight: height,
        optimizeForLatency: true,
        hardwareAcceleration: "prefer-hardware",
      });
      this.activeWidth = width;
      this.activeHeight = height;
      return true;
    } catch (_) {
      this.resetDecoder();
      this.reportDecodeFailure(codec, IDR_REASON_DECODE_ERROR);
      return false;
    }
  }

  resetDecoder() {
    this.videoEpoch += 1;
    this.closeVideoDecoder();
    for (const seq of Array.from(this.pendingVideo.keys())) this.dropSeq(seq);
    this.ring.clear();
    this.alphaBySeq.clear();
    this.pendingVideo.clear();
    this.awaitingKeyframe = true;
  }

  resetSession() {
    this.menuEpoch += 1;
    this.lastEmittedSeq = 0;
    this.lastEmittedMenuSeq = 0;
    this.lastIdrReqMs = -Infinity;
    this.consecutiveDecodeErrors = 0;
    this.errorCodec = null;
    this.resetDecoder();
  }

  checkWatchdog() {
    if (
      this.decoder &&
      this.awaitingOutput &&
      performance.now() - this.lastSubmitMs > 1200
    ) {
      const failedCodec = this.activeCodec;
      this.resetDecoder();
      this.reportDecodeFailure(failedCodec, IDR_REASON_WATCHDOG);
    }
  }

  submitStereo(msg) {
    if (msg.frameSeq <= this.lastEmittedSeq || this.ring.has(msg.frameSeq)) return;
    const totalW = msg.eyeWidth * 2;
    const hasAlpha = Boolean(msg.alphaPayload && msg.alphaPayload.byteLength > 0);
    const isKey = (msg.flags & 1) !== 0;

    if (msg.codec === CODEC_ZSTD_RGBA8) {
      this.consecutiveDecodeErrors = 0;
      this.errorCodec = null;
      if (this.decoder) {
        this.closeVideoDecoder();
        this.awaitingKeyframe = true;
      }
    } else {
      if (typeof VideoDecoder === "undefined") return;
      const dimsChanged = this.activeWidth !== totalW || this.activeHeight !== msg.eyeHeight;
      const needsInit = !this.decoder || this.activeCodec !== msg.codec || this.decoder.state !== "configured" || dimsChanged;
      if ((needsInit || this.awaitingKeyframe) && !isKey) {
        this.requestIdrThrottled(IDR_REASON_AWAITING_KEY);
        return;
      }
      if (needsInit && !this.ensureVideoDecoder(msg.codec, totalW, msg.eyeHeight)) return;
    }

    while (this.ring.size >= 12) this.dropSeq(this.ring.keys().next().value);
    const meta = {
      frameSeq: msg.frameSeq, timepoint: msg.timepoint, placementSeq: msg.placementSeq,
      codec: msg.codec, passthrough: (msg.flags & 2) !== 0, foveated: (msg.flags & 4) !== 0,
      eyeWidth: msg.eyeWidth, eyeHeight: msg.eyeHeight, fovStrength: msg.fovStrength,
      fovOverscan: msg.fovOverscan, fovCenters: msg.fovCenters, sourceEyes: msg.sourceEyes,
      hasAlpha, rgba: null,
    };
    this.ring.set(msg.frameSeq, meta);
    const epoch = this.videoEpoch;

    if (msg.codec !== CODEC_ZSTD_RGBA8) {
      try {
        this.decoder.decode(new EncodedVideoChunk({
          type: isKey ? "key" : "delta", timestamp: msg.frameSeq, data: msg.videoPayload,
        }));
      } catch (_) {
        this.dropSeq(msg.frameSeq);
        this.resetDecoder();
        this.reportDecodeFailure(msg.codec, IDR_REASON_DECODE_ERROR);
        return;
      }
      this.awaitingKeyframe = false;
      this.awaitingOutput = true;
      this.lastSubmitMs = performance.now();
    }

    if (hasAlpha) {
      this.worker.postMessage(
        { kind: "alpha", epoch, seq: msg.frameSeq, width: totalW, height: msg.eyeHeight, expectedLen: totalW * msg.eyeHeight, compressed: msg.alphaPayload },
        [msg.alphaPayload]
      );
    }
    if (msg.codec === CODEC_ZSTD_RGBA8) {
      this.worker.postMessage(
        { kind: "rgba", epoch, seq: msg.frameSeq, width: totalW, height: msg.eyeHeight, expectedLen: totalW * msg.eyeHeight * 4, compressed: msg.videoPayload },
        [msg.videoPayload]
      );
    }
  }

  submitMenu(msg) {
    if (msg.menuSeq <= this.lastEmittedMenuSeq) return;
    this.worker.postMessage(
      { kind: "menu", epoch: this.menuEpoch, seq: msg.menuSeq, width: msg.width, height: msg.height, expectedLen: msg.width * msg.height * 4, compressed: msg.payload },
      [msg.payload]
    );
  }
}
