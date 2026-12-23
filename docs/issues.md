# Open Issues

Verified open problems on `dev` (audited at `eb20fb3`, refined through two rounds of independent adversarial audits after commit `98b0708`; `main` (`e832c2f`, package version `0.2.0`) is 3 commits ahead of tag `v0.2.0`). Historical state-machine issues `#1`–`#14`, documentation drift, >700-LOC module debt, Milestone 1 (`I-01`, `I-02`, `I-03` sync/COM/PTS fixes, `I-04`, `I-05`), Milestone 2 (`I-07`, `I-08`, and `I-19` format/annotations/telemetry hardening), Milestone 3 (`I-11`, `I-12`, and `I-19` packaging), Milestone 4 (`I-17` morphology overhaul), Milestone 5 (`I-06` readback safety, `I-16` shader/atlas/page-table/picking hardening), and Milestone 6 (`I-09` Mailbox pacing, `I-10` HiDPI/zoom, `I-18` viewer/app state & HardSwap) have been resolved locally; remote multi-OS/Lavapipe CI verification for `I-01` and Windows AMD/Intel async hardware MFT support (`I-03` follow-up) remain tracked below.

## Summary

| ID | Priority | Crate / Area | Summary |
| --- | --- | --- | --- |
| **I-03** | **P2** | `m4d-video-enc` (Windows) | Follow-up: `MediaFoundationEncoder` uses sync MFTs only (no async AMD/Intel HW MFT encode yet) |
| **I-13** | **P1** | `m4d-vr` | 2-hand grab 180° flip, clipped virtual keyboard, overlay channel starvation, incomplete `PoseInput` finiteness checks |
| **I-14** | **P1** | `m4d-vr` (LAN security) | 64 MiB default WS message allocation (1 GiB LAN DoS), unbounded `event_tx`, per-connection-only PIN throttling |
| **I-15** | **P2** | `m4d-vr` (receiver / TLS) | Passthrough AR negotiation bugs, HEVC Level 4.0 ceiling, WebGL2 resource leaks, IPv6 URL/SAN & cert-churn bugs |
| **I-20** | **P3** | Workspace-wide | Minor UX, validation, and robustness edge cases |

---

## P1 — High (Data Integrity, Security, Performance & Core UX)

### I-13: VR 2-hand grab 180° flip, clipped keyboard, overlay starvation & `PoseInput` finiteness
- **Locations:** `crates/m4d-vr/src/rig.rs:405–422`, `crates/m4d-vr/src/menu/mod.rs:311–316`, `crates/m4d-app/src/vr_ui.rs:402–405`, `crates/m4d-vr/src/lib.rs:329–333, 600–610`, `crates/m4d-vr/src/lan/server.rs:218–222, 425`, `crates/m4d-vr/src/lan/protocol.rs:78–135`, `crates/m4d-vr/src/input.rs:88–95`, `crates/m4d-vr/src/slice.rs:144–150`
- **Details:**
  - `DatasetRig` integrates axial twist incrementally along the path but computes `total_swing` geodesically from `start_axis_room`, flipping 180° near a half-turn and introducing spherical-holonomy drift.
  - `VrMenuSurface` lays out `draw_ui(ui)` and `kb.show(ui)` sequentially inside a single non-scrolling `CentralPanel` (`512×640 pt`); fixed menu content (~502–532 pt) clips the bottom rows of the 194–216 pt virtual keyboard off the texture.
  - ~125 Hz uncoalesced `SceneOverlay` packets share `bounded(8)` `out_tx` with stereo/menu frames, filling the queue under Wi-Fi jitter and triggering stereo frame drops + IDR storms.
  - `PoseInput` validates `.is_finite()` only on `head_pos`/`head_rot`, not on `hands`/`eyes`/thumbsticks/trigger/grip, eye quaternion non-zero norm (`protocol.rs:79`), or `tan_left < tan_right && tan_bottom < tan_top`.
- **Fix & Perf Guardrails:**
  - Use incremental frame-to-frame composition where `step_twist` is extracted from the controller's incremental rotation projected onto `axis` (`delta_r = r_rot * prev_r_rot.inverse()`, or averaged across both hands) combined with `step_swing = DQuat::from_rotation_arc(prev_axis, axis)`: `(step_twist * step_swing * self.pose.rotation).normalize()`. Avoid an `(axis, right_up)` orthonormal basis (`rig.rs:374–376`), which suffers a gimbal-lock 180°/90° snap whenever the right controller's `+Y` approaches `±axis`.
  - Dock `VirtualKeyboard` in `egui::TopBottomPanel::bottom` before `CentralPanel`, and size `vr_ui.rs:403`'s `ScrollArea` from `ui.available_height()` instead of fixed `max_height(390.0)`.
  - Give `SceneOverlay` a dedicated 1-slot latest-wins overwrite buffer (`Mutex<Option<Vec<u8>>>`) drained once per send loop — eliminates stereo starvation while keeping 90 Hz laser/tip responsiveness.
  - Validate all `PoseInput` floats, non-zero eye quaternions, and frustum tangents once at decode/ingest.

### I-14: VR LAN DoS / memory exhaustion & unthrottled parallel PIN brute-forcing
- **Locations:** `crates/m4d-vr/src/lan/server.rs:18–20, 159, 412, 468–480, 550`
- **Details:** `tungstenite::accept` uses default `WebSocketConfig` (`64 MiB` max message size, `16 MiB` max frame) even though the largest valid client message is 289 bytes (up to 1 GiB across 16 unauthenticated connections); `event_tx` is unbounded; `BAD_PIN_DELAY` (500 ms) is per-thread only with no per-IP throttling. *(HTTP header reads at `server.rs:342` are already capped at 8 KiB + 5 s timeout.)*
- **Fix & Self-DoS Guardrails:**
  - Use `tungstenite::accept_with_config` with `max_message_size(Some(4096))`, `max_frame_size(Some(4096))`, and `read_buffer_size(4096)`.
  - Do **not** add a global PIN lockout (a rogue LAN peer could trivially lock out the legitimate headset). Use **per-source-IP exponential backoff** + cap unauthenticated concurrent sockets (e.g., 4 of 16, rejecting rate-limited IPs immediately without sleeping a worker thread) + optional PIN rotation/alert on sustained abuse.
  - Do **not** drop control events when bounding `event_tx`: keep `ClientPaired`/`ClientDisconnected`/`RequestIdr`/`SessionEvent` lossless and coalesce only `PoseInput` (and `FrameAck`) via latest-wins slots.

---

## P2 — Medium (VR Receiver, Shaders, Viewer State & Validation)

### I-03 (Follow-up): Windows AMD/Intel async hardware MFT support in `MediaFoundationEncoder`
- **Location:** `crates/m4d-video-enc/src/mediafoundation_ffi.rs` (`enum_sync_activates`), `crates/m4d-video-enc/src/mediafoundation.rs`
- **Details:** Milestone 1 moved `MediaFoundationEncoder` onto a dedicated MTA worker, added `CoInitializeEx`/`CoUninitialize` guards, iterated candidate activates, annotated all 28 `transmute` calls, and made `frame_index` monotonic on error. To avoid `MF_E_TRANSFORM_ASYNC_LOCKED`, `enum_sync_activates` restricts enumeration to `MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER`, which excludes asynchronous AMD AMF and Intel QSV hardware MFTs (falling back to CPU software H.264 or `LosslessZstd` when SW HEVC is absent). NVIDIA GPUs continue to use `NvencEncoder`.
- **Fix:** Implement async MFT support (`MF_TRANSFORM_ASYNC_UNLOCK` + `IMFMediaEventGenerator`) when hardware AMD/Intel Windows encode is prioritized. *(Also note: confirm the new `ci.yml` 3-OS matrix and Lavapipe `gpu-tests` job pass on GitHub Actions upon next push.)*

### I-15: VR Passthrough AR negotiation, WebCodecs HEVC level, WebGL2 leaks & IPv6/TLS bugs
- **Locations:** `crates/m4d-vr/src/lib.rs:292–304`, `crates/m4d-vr/receiver/app.js:18, 83–91, 115–123, 148–165, 236–243`, `crates/m4d-vr/receiver/decode.js:8, 90–156, 188–191, 301–348`, `crates/m4d-vr/src/lan/server.rs:138–149`, `crates/m4d-vr/src/lan/tls.rs:11–29`
- **Details:**
  - Host ignores `caps.supports_ar`; receiver never resets `isArMode` on XR end; `requestModeSwitch` runs inside `ws.onmessage` without transient user activation (ejecting headsets to 2D). Consider toggling opaque-vs-transparent clear color inside a single `immersive-ar` session on AR-capable headsets (avoiding teardown entirely), or showing a non-destructive mode-switch prompt instead of calling `xrSession.end()` blindly.
  - `HEVC_CODEC` hardcodes Level 4.0 (`hvc1.1.6.L120.90`, 1080p@30) for 2K–4K VR stereo (upgrade to Level 5.1/5.2 `L153`/`L156` or probe progressively in `detectCaps()`); decode errors loop on `RequestIdr` without codec fallback; `decodeServerMessage` lacks bounds checks; worker alpha errors leave `awaitingOutput = true` (spurious watchdog reset).
  - `XrGlRenderer::dispose()` is never called on XR session end or disconnect, leaking WebGL2 textures/VAOs.
  - IPv6 URLs omit `[...]` brackets; explicit non-loopback `bind_addr` is overridden by `primary_lan_ip()` (only substitute when unspecified); `tls.rs` omits `::1` SAN and keys cached certs on rotating link-local (`fe80::`) / temporary privacy IPv6 addresses.

---

## P3 — Low (Minor Edge Cases & Polish)

### I-20: Minor cross-crate edge cases
- **`m4d-app`:** `format_compact_scientific` loops infinitely for `f64 >= 1.795e308` (`intensity_window.rs:129–163`, trivial 2-line guard); `TrackTool::Edit` commits twice per drag (`viewer_input.rs:255, 498`; `viewer_ui.rs:144`); locked track buttons remain enabled (`tracks_ui.rs:193–213`); `default_filtering`/`show_crosshairs` aren't saved back to `config`; releasing Focus drag over floating chrome leaves egui drag temp state until next frame off chrome; `seg_ui.rs:397` hardcodes `"µm"`; `vr_ui.rs:307` displays 0-based timepoints.
- **`m4d-annotations` / `m4d-packaging` / `m4d-format` / `m4d-vr`:** Store-layer `locked` guard omitted in `delete_label`, `clear_label_at_t`, `delete_track`, and `TracksStore::undo`/`redo`; `append_shard_bytes` leaves dirty buffer on partial error (`package_writer.rs:205–216`); `existing_ancestor` probes `/` for relative nonexistent paths (`os.rs:394–402`); `apply_brush_stroke` passes unchanged chunks to `apply_l0_edits`; `zstd-worker.js` caches a trapped WASM instance after `panic = "abort"` and omits `expectedLen <= i32::MAX`.

---

## Cross-Issue Dependencies

- `I-13 ↔ I-14`: Both refactor `crates/m4d-vr/src/lan/server.rs` channel topology (latest-wins `SceneOverlay` outbound + coalesced `PoseInput` / lossless control inbound).
- `I-15 ↔ I-13`: `caps.supports_ar` and Passthrough UX interact with `vr_ui.rs` and the VR menu layout.
