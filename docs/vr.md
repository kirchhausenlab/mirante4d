# VR & Passthrough AR

Mirante4D includes a pure-Rust LAN WebXR streaming host (`m4d-vr`) and hardware video encoder crate (`m4d-video-enc`) targeting standalone headsets (such as Meta Quest 3) over Wi-Fi with zero headset app installation and zero external desktop dependencies.

## Transport & Pairing

- **Single-Port HTTPS + `wss://`**: One `std::net::TcpListener` + `rustls` acceptor serves the embedded WebXR ES-module receiver (`index.html`, `app.js`, `gl.js`, `decode.js`, `zstd-worker.js`, `zstd.wasm`, `controllers.bin`) over HTTPS and upgrades `/ws` to `wss://` on the same `host:port`, satisfying Meta Quest Browser's self-signed TLS rules.
- **Persisted LAN SAN-IP Certificate**: Generated with `rcgen` using explicit LAN interface IP SANs, stored in user config with owner-only permissions (`0700` dir, `0600` private key on Unix), and regenerated automatically if the host IP changes.
- **One-Time Pairing**: Entering VR displays a static QR code and 6-digit PIN on the desktop screen and pauses desktop viewport rendering. Active paired sessions are never displaced until a new client authenticates with the valid PIN (constant-time comparison with 500 ms backoff on invalid PINs and a 16-connection concurrency cap). The single active `ViewerSession` and `VolumeRenderer` remain loaded in place so switching between Desktop and VR preserves all state, channels, annotations, and resident GPU bricks.
- **Low-Latency Flow Control**: `TCP_NODELAY = true` with an explicit 2-frame stereo receiver-ACK credit cap, 1-frame menu upload credit cap (throttled to ~25 Hz), and watchdog-triggered `RequestIdr` recovery.

## Stereo Rendering, Foveation & Video Pipeline

- **Shared Dual-Eye Residency**: `ViewerSession::step_stereo_residency` computes one unified LOD across both eye frusta (`Projection::Frustum`) and uploads bricks once into the shared `VolumeRenderer` atlas.
- **Hybrid-Safe Fixed Foveation**: `FoveationMode::Strong` (`strength = 3.0`, `1.18×` overscan, projected head-forward center per eye) keeps Pass 1 rasterized geometry unwarped while Pass 2 remaps ray directions via exact `inverse_foveate` and samples `geom_color_tex`/`geom_depth_tex` at unwarped linear UVs, with matching receiver-side unwarp and 90 Hz rotational timewarp.
- **Interactive Motion Scaling**: Active dataset grabs or slice placement render at `0.75×` eye resolution (16-pixel macroblock aligned) and settle back to `1.0×` native resolution once motion stops.
- **BT.709 Full-Range Video & Lossless Fallback**:
  - `m4d-render::RgbaToNv12Pass` packs dual-eye side-by-side RGBA8 into BT.709 Full-Range NV12 on the GPU.
  - `m4d-video-enc` probes platform hardware encoders dynamically (`NVENC` → `VA-API` on Linux, `VideoToolbox` on macOS, `NVENC` → `MediaFoundation` on Windows) and falls back cleanly to multi-threaded Zstd lossless (`RGBA8`, decompressed on the headset inside a Web Worker running Rust-compiled `zstd.wasm`) whenever hardware encode silicon is unavailable (e.g., datacenter A100 GPUs).

## Passthrough AR & 6-DoF Slice Plane

- **Passthrough AR (`immersive-ar`)**: Toggling Passthrough switches the WebXR session between `immersive-vr` and `immersive-ar` without re-pairing. All seven specialized volume pipelines and `hover_pipeline` output premultiplied alpha over transparent black; `R8AlphaPackPass` packs stereo R8 opacity only when Passthrough is enabled, and the receiver keys `(alpha_plane, source_eye_poses)` by `EncodedVideoChunk.timestamp = frame_seq` inside `VideoDecoder.output`.
- **6-DoF VR Slice (`VrSliceRig`)**: Supports `Off`, `Clip + slice` (analytical half-space `clip_plane` shifted by dynamic `0.01 * um_per_meter` along the plane normal to prevent Z-fighting while rendering step-0 analytical cut-face normals), `Clip only`, and `Slice only`, framed by physical 4-bar geometry and backed by a retained `512×512` `OffscreenTarget`.

## Controls, Offscreen Menu & 3D Authoring

- **6-DoF Dataset Grab (`DatasetRig`)**: Dataset fits 50 cm ahead of the headset (`0.80–1.80 m` height). Holding both triggers locks the fractional-voxel anchor between both calibrated grip contact points `(0, -0.018208, -0.054841) m` for translation, scale, orientation, and continuous right-wrist axial twist, guarded by a `10 cm` minimum span. Pulling Left Grip cancels and restores the pre-grab pose; headset recenter (`reference_reset_seq`) re-fits in front of the user.
- **Offscreen `egui` Wrist Menu**: Left X/Y button (`BTN_MENU`) toggles a `1024×1280` depth-tested anisotropic quad attached to the left controller, driven by the right-hand laser ray, trigger, thumbstick scroll, and a focus-preserving numeric + QWERTY virtual keyboard. Shares `UiSurface::Vr` panels with `m4d-app` while omitting desktop-only controls and native OS file dialogs.
- **3D Authoring (`VrAuthoringState`)**:
  - **Admission Gate**: New 3D strokes, fills, and track edits are admitted only when the headset's last acknowledged `shown_timepoint` and `shown_placement_seq` match the host's current state.
  - **Segmentation**: Right Trigger inside the dataset paints/erases with a 3D spherical brush (via `begin_seg_stroke_3d_sphere` without altering desktop `brush_3d`), triggers Connected Fill (`PaintFill`), erases components (`EraseFill`), or picks labels (`PickLabel`). Left Grip cancels an in-progress stroke.
  - **Tracks**: Right Trigger places, drags (`Edit`, cancelable via Left Grip), or erases 3D track points at the grip contact point.
  - **Shortcuts & Cues**: Right thumbstick X scrubs timepoints; Y nudges active VR slice depth or cycles segmentation labels; Right A/B execute Undo/Redo. Local 90 Hz spheres display inside/proximity status, the active label/track color beside the right tip, and the detached ceiling light cue when world-space lighting is enabled.
