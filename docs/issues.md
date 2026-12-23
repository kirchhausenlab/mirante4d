# Open Issues

Verified open problems on `dev` (audited at `eb20fb3`, refined through two rounds of independent adversarial audits after commit `98b0708`; `main` (`e832c2f`, package version `0.2.0`) is 3 commits ahead of tag `v0.2.0`). Historical state-machine issues `#1`–`#14`, documentation drift, >700-LOC module debt, Milestone 1 (`I-01`, `I-02`, `I-03` sync/COM/PTS fixes, `I-04`, `I-05`), Milestone 2 (`I-07`, `I-08`, and `I-19` format/annotations/telemetry hardening), Milestone 3 (`I-11`, `I-12`, and `I-19` packaging), Milestone 4 (`I-17` morphology overhaul), Milestone 5 (`I-06` readback safety, `I-16` shader/atlas/page-table/picking hardening), Milestone 6 (`I-09` Mailbox pacing, `I-10` HiDPI/zoom, `I-18` viewer/app state & HardSwap), and Milestone 7 (`I-13` VR grab/keyboard/overlay/PoseInput, `I-14` LAN security, `I-15` AR negotiation/HEVC/WebGL2 teardown/IPv6 TLS) have been resolved locally; remote multi-OS/Lavapipe CI verification for `I-01`, Windows AMD/Intel async hardware MFT support (`I-03` follow-up), and `I-20` remain tracked below.

## Summary

| ID | Priority | Crate / Area | Summary |
| --- | --- | --- | --- |
| **I-03** | **P2** | `m4d-video-enc` (Windows) | Follow-up: `MediaFoundationEncoder` uses sync MFTs only (no async AMD/Intel HW MFT encode yet) |
| **I-20** | **P3** | Workspace-wide | Minor UX, validation, and robustness edge cases |

---

## P2 — Medium (Platform Follow-up)

### I-03 (Follow-up): Windows AMD/Intel async hardware MFT support in `MediaFoundationEncoder`
- **Location:** `crates/m4d-video-enc/src/mediafoundation_ffi.rs` (`enum_sync_activates`), `crates/m4d-video-enc/src/mediafoundation.rs`
- **Details:** Milestone 1 moved `MediaFoundationEncoder` onto a dedicated MTA worker, added `CoInitializeEx`/`CoUninitialize` guards, iterated candidate activates, annotated all 28 `transmute` calls, and made `frame_index` monotonic on error. To avoid `MF_E_TRANSFORM_ASYNC_LOCKED`, `enum_sync_activates` restricts enumeration to `MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER`, which excludes asynchronous AMD AMF and Intel QSV hardware MFTs (falling back to CPU software H.264 or `LosslessZstd` when SW HEVC is absent). NVIDIA GPUs continue to use `NvencEncoder`.
- **Fix:** Implement async MFT support (`MF_TRANSFORM_ASYNC_UNLOCK` + `IMFMediaEventGenerator`) when hardware AMD/Intel Windows encode is prioritized. *(Also note: confirm the new `ci.yml` 3-OS matrix and Lavapipe `gpu-tests` job pass on GitHub Actions upon next push.)*

---

## P3 — Low (Minor Edge Cases & Polish)

### I-20: Minor cross-crate edge cases
- **`m4d-app`:** `format_compact_scientific` loops infinitely for `f64 >= 1.795e308` (`intensity_window.rs:129–163`, trivial 2-line guard); `TrackTool::Edit` commits twice per drag (`viewer_input.rs:255, 498`; `viewer_ui.rs:144`); locked track buttons remain enabled (`tracks_ui.rs:193–213`); `default_filtering`/`show_crosshairs` aren't saved back to `config`; releasing Focus drag over floating chrome leaves egui drag temp state until next frame off chrome; `seg_ui.rs:397` hardcodes `"µm"`; `vr_ui.rs:307` displays 0-based timepoints.
- **`m4d-annotations` / `m4d-packaging` / `m4d-format` / `m4d-vr`:** Store-layer `locked` guard omitted in `delete_label`, `clear_label_at_t`, `delete_track`, and `TracksStore::undo`/`redo`; `append_shard_bytes` leaves dirty buffer on partial error (`package_writer.rs:205–216`); `existing_ancestor` probes `/` for relative nonexistent paths (`os.rs:394–402`); `apply_brush_stroke` passes unchanged chunks to `apply_l0_edits`; `zstd-worker.js` caches a trapped WASM instance after `panic = "abort"` and omits `expectedLen <= i32::MAX`.
