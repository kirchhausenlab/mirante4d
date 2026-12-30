use crate::hex_encode;
use std::path::Path;
use std::process::Command;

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
    let gl_js = receiver_dir.join("gl.js");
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

const [decodeJsPath, workerJsPath, wasmPath, glJsPath, rawHex, compHex] = process.argv.slice(1);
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
    this.configs = [];
    this.closed = false;
    FakeVideoDecoder.instances.push(this);
  }
  configure(cfg) {
    this.cfg = cfg;
    this.configs.push(cfg);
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
const fetchesBeforeTrap = fetchAttempts;
await selfObj.onmessage({ data: { kind: "rgba", epoch: 1, seq: 4, width: 4, height: 4, expectedLen: 64, compressed: compBytes.slice().buffer } });
assert.ok(workerReplies[3].error.includes("wasm trap"));
assert.equal(liveAllocs, 0);

forceTrap = false;
await selfObj.onmessage({ data: { kind: "rgba", epoch: 1, seq: 5, width: 4, height: 4, expectedLen: 64, compressed: compBytes.slice().buffer } });
assert.equal(fetchAttempts, fetchesBeforeTrap + 1);
assert.equal(workerReplies[4].error, undefined);
assert.equal(toHex(workerReplies[4].data), rawHex);
assert.equal(liveAllocs, 0);

const fetchesBeforeInvalid = fetchAttempts;
const invalidLens = [0x80000000, 0, -1, 1.5, Number.NaN, Number.POSITIVE_INFINITY];
for (const [idx, badLen] of invalidLens.entries()) {
  await selfObj.onmessage({ data: { kind: "rgba", epoch: 1, seq: 6 + idx, width: 4, height: 4, expectedLen: badLen, compressed: compBytes.slice().buffer } });
  assert.equal(workerReplies[5 + idx].error, "invalid zstd input");
}
assert.equal(fetchAttempts, fetchesBeforeInvalid);
assert.equal(liveAllocs, 0);

assert.equal(mod.HEVC_CODEC, "hvc1.1.6.L153.90");
assert.ok(mod.HEVC_CODEC_CANDIDATES.includes("hvc1.1.6.L156.90"));
assert.equal(mod.decodeServerMessage(new ArrayBuffer(0)), null);
assert.equal(mod.decodeServerMessage(new ArrayBuffer(1)), null);
for (const [tag, minLen] of [[0x81, 11], [0x82, 144], [0x83, 18], [0x84, 201], [0x85, 7]]) {
  const shortBuf = new ArrayBuffer(minLen - 1);
  const shortDv = new DataView(shortBuf);
  shortDv.setUint8(0, mod.PROTO_VER);
  shortDv.setUint8(1, tag);
  assert.equal(mod.decodeServerMessage(shortBuf), null);
}
const overflowPair = new ArrayBuffer(11);
const pairDv = new DataView(overflowPair);
pairDv.setUint8(0, mod.PROTO_VER);
pairDv.setUint8(1, mod.MSG_PAIR_RESP);
pairDv.setUint32(7, 0xffffffff, true);
assert.equal(mod.decodeServerMessage(overflowPair), null);
const overflowMenu = new ArrayBuffer(18);
const menuDv = new DataView(overflowMenu);
menuDv.setUint8(0, mod.PROTO_VER);
menuDv.setUint8(1, mod.MSG_MENU_TEX);
menuDv.setUint32(14, 0xffffffff, true);
assert.equal(mod.decodeServerMessage(overflowMenu), null);
const overflowSf = new ArrayBuffer(144);
const sfDv = new DataView(overflowSf);
sfDv.setUint8(0, mod.PROTO_VER);
sfDv.setUint8(1, mod.MSG_STEREO_FRAME);
sfDv.setUint32(136, 0xffffffff, true);
assert.equal(mod.decodeServerMessage(overflowSf), null);
const overflowAlpha = new ArrayBuffer(144);
const alphaDv = new DataView(overflowAlpha);
alphaDv.setUint8(0, mod.PROTO_VER);
alphaDv.setUint8(1, mod.MSG_STEREO_FRAME);
alphaDv.setUint32(140, 0xffffffff, true);
assert.equal(mod.decodeServerMessage(overflowAlpha), null);
const combinedOverflow = new ArrayBuffer(148);
const combDv = new DataView(combinedOverflow);
combDv.setUint8(0, mod.PROTO_VER);
combDv.setUint8(1, mod.MSG_STEREO_FRAME);
combDv.setUint32(136, 3, true);
combDv.setUint32(140, 3, true);
assert.equal(mod.decodeServerMessage(combinedOverflow), null);

const alphaErrReasons = [];
const alphaDec = new mod.FramePipelineDecoder(() => {}, () => {}, (r) => alphaErrReasons.push(r));
const alphaWorker = FakeWorker.instances[FakeWorker.instances.length - 1];
alphaDec.submitStereo(makeMsg(1, mod.CODEC_H264, 1, true));
assert.equal(alphaDec.awaitingOutput, true);
const ae = alphaWorker.posted[0].epoch;
alphaWorker.emit({ kind: "alpha", epoch: ae, seq: 1, error: "bad alpha" });
assert.equal(alphaDec.awaitingOutput, false);
const healthyVd = alphaDec.decoder;
fakeNow += 2000;
alphaDec.checkWatchdog();
assert.equal(alphaDec.decoder, healthyVd);
assert.equal(alphaErrReasons.length, 0);

const fbReasons = [];
const fbDec = new mod.FramePipelineDecoder(() => {}, () => {}, (r) => fbReasons.push(r));
fbDec.submitStereo(makeMsg(1, mod.CODEC_HEVC, 1, false));
fbDec.decoder.init.error(new Error("e1"));
fbDec.submitStereo(makeMsg(2, mod.CODEC_HEVC, 1, false));
fbDec.decoder.init.error(new Error("e2"));
fbDec.submitStereo(makeMsg(3, mod.CODEC_HEVC, 1, false));
fbDec.decoder.init.error(new Error("e3"));
assert.deepEqual(fbReasons, [mod.IDR_REASON_DECODE_ERROR, mod.IDR_REASON_CODEC_FALLBACK]);

assert.ok(mod.H264_CODEC_CANDIDATES.includes("avc1.640034"));
assert.ok(mod.H264_CODEC_CANDIDATES.includes("avc1.42e02a"));
const resIdrs = [];
const resDec = new mod.FramePipelineDecoder(() => {}, () => {}, (r) => resIdrs.push(r));
resDec.setH264Codec("avc1.640033");
const makeSizedMsg = (seq, ew, eh, flags) => ({
  ...makeMsg(seq, mod.CODEC_H264, flags, false),
  eyeWidth: ew,
  eyeHeight: eh,
});
resDec.submitStereo(makeSizedMsg(1, 8, 8, 1));
const resVd = resDec.decoder;
assert.equal(resVd.cfg.codec, "avc1.640033");
assert.equal(resVd.cfg.codedWidth, 16);
assert.equal(resVd.cfg.codedHeight, 8);
resDec.submitStereo(makeSizedMsg(2, 16, 16, 0));
assert.equal(resIdrs[resIdrs.length - 1], mod.IDR_REASON_AWAITING_KEY);
assert.equal(resVd.configs.length, 1);
resDec.submitStereo(makeSizedMsg(3, 16, 16, 1));
assert.equal(resDec.decoder, resVd);
assert.equal(resVd.configs.length, 2);
assert.equal(resVd.cfg.codedWidth, 32);
assert.equal(resVd.cfg.codedHeight, 16);

const negPoseBuf = mod.encodePoseInput({
  generation: 1, poseSeq: 1, timestampUs: -50, modeAr: false,
  headPos: [0, 1.5, 0], headRot: [0, 0, 0, 1],
  eyes: [
    { pos: [0, 1.5, 0], rot: [0, 0, 0, 1], tanLeft: -1, tanRight: 1, tanBottom: -1, tanTop: 1 },
    { pos: [0, 1.5, 0], rot: [0, 0, 0, 1], tanLeft: -1, tanRight: 1, tanBottom: -1, tanTop: 1 },
  ],
  hands: [
    { connected: false, gripPos: [0,0,0], gripRot: [0,0,0,1], aimPos: [0,0,0], aimRot: [0,0,0,1], trigger: 0, grip: 0, thumbstick: [0,0], buttons: 0 },
    { connected: false, gripPos: [0,0,0], gripRot: [0,0,0,1], aimPos: [0,0,0], aimRot: [0,0,0,1], trigger: 0, grip: 0, thumbstick: [0,0], buttons: 0 },
  ],
  referenceResetSeq: 0,
});
assert.equal(new DataView(negPoseBuf).getBigUint64(10, true), 0n);

const glMod = await import(pathToFileURL(glJsPath).href);
const makeFakeGl = (compileOk = true) => ({
  VERTEX_SHADER: 1, FRAGMENT_SHADER: 2, COMPILE_STATUS: 3, LINK_STATUS: 4,
  ARRAY_BUFFER: 5, ELEMENT_ARRAY_BUFFER: 6, STATIC_DRAW: 7, DYNAMIC_DRAW: 8, FLOAT: 9,
  TEXTURE_2D: 10, TEXTURE_WRAP_S: 11, TEXTURE_WRAP_T: 12, CLAMP_TO_EDGE: 13,
  TEXTURE_MIN_FILTER: 14, TEXTURE_MAG_FILTER: 15, LINEAR: 16, LINEAR_MIPMAP_LINEAR: 17,
  UNPACK_ALIGNMENT: 18, RGBA: 19, UNSIGNED_BYTE: 20, R8: 21, RED: 22,
  createShader: () => ({}), shaderSource() {}, compileShader() {}, deleteShader() {},
  getShaderParameter: () => compileOk, getShaderInfoLog: () => "mock shader err",
  createProgram: () => ({}), attachShader() {}, linkProgram() {}, deleteProgram() {},
  getProgramParameter: () => true, getProgramInfoLog: () => "",
  getUniformLocation: () => ({}),
  createVertexArray: () => ({}), bindVertexArray() {}, deleteVertexArray() {},
  createBuffer: () => ({}), bindBuffer() {}, bufferData() {}, deleteBuffer() {},
  enableVertexAttribArray() {}, vertexAttribPointer() {},
  createTexture: () => ({}), bindTexture() {}, texParameteri() {}, pixelStorei() {}, texImage2D() {}, deleteTexture() {},
  getExtension: () => null,
});
assert.throws(() => new glMod.XrGlRenderer(makeFakeGl(false)), /mock shader err/);
const fakeGl = makeFakeGl(true);
globalThis.fetch = async () => ({ ok: false });
const xrGl = new glMod.XrGlRenderer(fakeGl);
xrGl.uploadStereo({
  meta: { eyeWidth: 576, eyeHeight: 576 },
  videoFrame: { codedWidth: 1152, codedHeight: 640, displayWidth: 1152, displayHeight: 576, visibleRect: { width: 1152, height: 576 } },
});
assert.deepEqual(xrGl.visScale, [1, 1]);
xrGl.uploadStereo({
  meta: { eyeWidth: 576, eyeHeight: 576 },
  videoFrame: { codedWidth: 1152, codedHeight: 640, displayWidth: 1152, displayHeight: 640, visibleRect: { width: 1152, height: 640 } },
});
assert.ok(Math.abs(xrGl.visScale[0] - 1) < 1e-6 && Math.abs(xrGl.visScale[1] - 576 / 640) < 1e-6);
xrGl.dispose();
"#;

    let output = Command::new("node")
        .arg("--input-type=module")
        .arg("-e")
        .arg(script)
        .arg(&decode_js)
        .arg(&worker_js)
        .arg(&wasm_path)
        .arg(&gl_js)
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
