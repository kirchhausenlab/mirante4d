let wasmPromise = null;

function ensureWasm() {
  if (!wasmPromise) {
    wasmPromise = fetch("/zstd.wasm")
      .then((r) => {
        if (!r.ok) throw new Error(`zstd.wasm HTTP ${r.status}`);
        return r.arrayBuffer();
      })
      .then((b) => WebAssembly.instantiate(b, {}))
      .then(({ instance }) => ({ inst: instance.exports, mem: instance.exports.memory }))
      .catch((err) => {
        wasmPromise = null;
        throw err;
      });
  }
  return wasmPromise;
}

self.onmessage = async (ev) => {
  const { kind, epoch, seq, width, height, expectedLen, compressed } = ev.data;
  try {
    const src = new Uint8Array(compressed);
    if (src.length === 0 || !Number.isInteger(expectedLen) || expectedLen <= 0) {
      self.postMessage({ kind, epoch, seq, error: "invalid zstd input" });
      return;
    }
    const { inst, mem } = await ensureWasm();
    let srcPtr = 0;
    let dstPtr = 0;
    try {
      srcPtr = inst.alloc(src.length);
      dstPtr = inst.alloc(expectedLen);
      if (!srcPtr || !dstPtr) {
        self.postMessage({ kind, epoch, seq, error: "wasm alloc failed" });
        return;
      }
      new Uint8Array(mem.buffer, srcPtr, src.length).set(src);
      const written = inst.decompress(srcPtr, src.length, dstPtr, expectedLen);
      if (written !== expectedLen) {
        self.postMessage({ kind, epoch, seq, error: `zstd size mismatch ${written} != ${expectedLen}` });
        return;
      }
      const copy = new Uint8Array(expectedLen);
      copy.set(new Uint8Array(mem.buffer, dstPtr, expectedLen));
      const outBuf = copy.buffer;
      self.postMessage({ kind, epoch, seq, width, height, data: outBuf }, [outBuf]);
    } finally {
      if (srcPtr) inst.dealloc(srcPtr, src.length);
      if (dstPtr) inst.dealloc(dstPtr, expectedLen);
    }
  } catch (err) {
    self.postMessage({ kind, epoch, seq, error: String(err) });
  }
};
