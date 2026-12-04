let wasmPromise = null;

function ensureWasm() {
  if (!wasmPromise) {
    wasmPromise = fetch("/zstd.wasm")
      .then((r) => r.arrayBuffer())
      .then((b) => WebAssembly.instantiate(b, {}))
      .then(({ instance }) => ({ inst: instance.exports, mem: instance.exports.memory }));
  }
  return wasmPromise;
}

self.onmessage = async (ev) => {
  const { kind, seq, width, height, expectedLen, compressed } = ev.data;
  try {
    const { inst, mem } = await ensureWasm();
    const src = new Uint8Array(compressed);
    const srcPtr = inst.alloc(src.length);
    const dstPtr = inst.alloc(expectedLen);
    if (!srcPtr || !dstPtr) {
      if (srcPtr) inst.dealloc(srcPtr, src.length);
      if (dstPtr) inst.dealloc(dstPtr, expectedLen);
      self.postMessage({ kind, seq, error: "wasm alloc failed" });
      return;
    }
    new Uint8Array(mem.buffer, srcPtr, src.length).set(src);
    const written = inst.decompress(srcPtr, src.length, dstPtr, expectedLen);
    let outBuf = null;
    if (written >= 0) {
      const copy = new Uint8Array(written);
      copy.set(new Uint8Array(mem.buffer, dstPtr, written));
      outBuf = copy.buffer;
    }
    inst.dealloc(srcPtr, src.length);
    inst.dealloc(dstPtr, expectedLen);
    if (outBuf) self.postMessage({ kind, seq, width, height, data: outBuf }, [outBuf]);
    else self.postMessage({ kind, seq, error: `zstd error ${written}` });
  } catch (err) {
    self.postMessage({ kind, seq, error: String(err) });
  }
};
