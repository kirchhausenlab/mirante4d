# VR & Passthrough AR

Mirante4D includes a pure-Rust LAN WebXR host (`m4d-vr`) and hardware video encoder crate (`m4d-video-enc`) targeting standalone headsets (such as Meta Quest 3) over local Wi-Fi with zero headset app installation.

## Transport & Pairing

- **Single-Port HTTPS + `wss://`:** One `TcpListener` + `rustls` acceptor serves the embedded WebXR ES-module receiver (`index.html`, `app.js`, `gl.js`, `decode.js`, `zstd-worker.js`, `zstd.wasm`, `controllers.bin`) over HTTPS and upgrades incoming WebSocket requests (`Upgrade: websocket`, requested at `/ws` by the receiver) on the same `host:port`.
- **Persisted LAN SAN-IP Certificate:** Generated via `rcgen` with host LAN IP SANs, stored in user config (`0700` dir, `0600` key on Unix), and renewed automatically on IP change or within 7 days of its 365-day expiry.
- **Pairing & Flow Control:** Entering VR displays a QR code and 6-digit PIN and pauses desktop viewport rendering while keeping `ViewerSession` and `VolumeRenderer` resident in place. Active paired sessions are only displaced after valid PIN authentication (constant-time comparison, 500 ms backoff on invalid PIN, 16 concurrent connection cap). Streaming uses `TCP_NODELAY`, a 2-frame stereo receiver-ACK credit cap, and a 1-frame menu credit cap throttled to `33 ms` (~30 Hz). On timeout, the host `CreditPipeline` runs a `1500 ms` watchdog that locally clears in-flight credits and sets `pending_idr = true`, while the headset receiver runs a `1200 ms` decoder watchdog that resets `VideoDecoder` and sends `RequestIdr`.

## Stereo Rendering, Foveation & Video Pipeline

- **Shared Dual-Eye Residency:** `ViewerSession::step_stereo_residency` plans one unified LOD across both eye frusta (`Projection::Frustum`) and uploads bricks once into the shared `VolumeRenderer` atlas.
- **Hybrid-Safe Fixed Foveation:** `FoveationMode::Strong` (`strength = 3.0`, `1.18×` overscan, projected head-forward center per eye) rasterizes Pass 1 unwarped while Pass 2 remaps rays via `inverse_foveate` and samples Pass 1 buffers at linear UVs, matched by receiver unwarp and 90 Hz rotational timewarp.
- **Interactive Motion Scaling:** Active dataset grabs or slice placement render at `0.75×` eye resolution (16-pixel macroblock aligned) and settle back to `1.0×` when motion stops.
- **BT.709 Full-Range Video & Lossless Fallback:** `m4d-render::RgbaToNv12Pass` packs dual-eye RGBA8 into BT.709 Full-Range NV12 on the GPU; `m4d-video-enc` probes `NVENC` → `VA-API` (Linux), `VideoToolbox` (macOS), or `NVENC` → `MediaFoundation` (Windows) and falls back to multi-threaded Zstd lossless (`RGBA8`, decoded in a Web Worker via `zstd.wasm`).

## Passthrough AR & 6-DoF Slice Plane

- **Passthrough AR (`immersive-ar`):** All seven volume pipelines and `hover_pipeline` emit premultiplied alpha; `R8AlphaPackPass` packs stereo R8 opacity when Passthrough is enabled, and the receiver pairs `(alpha_plane, source_eye_poses)` by `EncodedVideoChunk.timestamp = frame_seq`. Toggling Passthrough sends a mode-switch command without re-pairing (browsers enforcing transient user activation for `navigator.xr.requestSession` return to the 2D page for a tap to enter the new mode; see `docs/issues.md` I-15).
- **6-DoF VR Slice (`VrSliceRig`):** Supports `Off`, `Clip + slice` (analytical half-space `clip_plane` shifted by `0.01 * um_per_meter` along the plane normal with step-0 analytical cut-face normals), `Clip only`, and `Slice only`, framed by 4-bar geometry and backed by a `512×512` `OffscreenTarget`.

## Controls, Wrist Menu & 3D Authoring

- **6-DoF Dataset Grab (`DatasetRig`):** Initial fit places the dataset 50 cm ahead (`0.80–1.80 m` height). Holding both triggers anchors between calibrated grip contact points `(0, -0.018208, -0.054841) m` (`10 cm` minimum span); Left Grip cancels and restores the pre-grab pose; headset recenter re-fits in front of the user.
- **Wrist Menu:** Left X/Y (`BTN_MENU`) toggles a `1024×1280` depth-tested quad on the left controller driven by the right laser ray, trigger, thumbstick scroll, and a numeric/QWERTY virtual keyboard, sharing `UiSurface::Vr` panels from `m4d-app`.
- **3D Authoring (`VrAuthoringState`):** Admitted only when the headset's acknowledged `shown_timepoint` and `shown_placement_seq` match host state. Supports 3D spherical brush/erase (`begin_seg_stroke_3d_sphere`), Connected Fill, Erase Fill, Pick Label, 3D track Place/Edit/Erase, Left Grip cancel, Right thumbstick X timepoint scrub / Y slice nudge or label cycle, Right A/B Undo/Redo, and 90 Hz local tip/status/light indicator spheres.
