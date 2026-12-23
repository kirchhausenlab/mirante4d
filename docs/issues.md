# Open Issues

Verified open problems on `dev` (audited at `eb20fb3`, file paths updated after module splits; `main` (`e832c2f`, package version `0.2.0`) is 3 commits ahead of tag `v0.2.0`). Historical state-machine issues `#1`–`#14`, documentation drift, and >700-LOC module debt have already been resolved.

## Summary

| ID | Priority | Crate / Area | Summary |
| --- | --- | --- | --- |
| **I-01** | **P0** | CI / `m4d-render` tests | GitHub Actions CI fails on Rust 1.100 (`chunks_exact_to_as_chunks`) and skips GPU/macOS/Windows targets |
| **I-02** | **P0** | `m4d-video-enc` (Windows) | 28 untyped `transmute` calls fail `cargo clippy -- -D warnings` on Windows |
| **I-03** | **P0** | `m4d-video-enc` (Windows/macOS) | `MediaFoundationEncoder` fails on locked async HW MFTs, misses `CoInitializeEx`, marks COM `Send`; duplicate PTS on failure (MF & VT) |
| **I-04** | **P0** | `m4d-video-enc` (Linux) | `VaApiEncoder` writes wrong H.264 `pic_fields` and `vui_fields` bit offsets, contradicting packed SPS/PPS |
| **I-05** | **P0** | `m4d-app` / macOS bundle | Bundled macOS `.app` cannot open `.m4d` datasets via Finder or Open dialog |
| **I-06** | **P0** | `m4d-render` | Calling `Buffer::unmap()` after `map_async` error panics in `wgpu` (`BufferAccessError::NotMapped`) |
| **I-07** | **P1** | `m4d-annotations` / `m4d-packaging` | Packaged & exported SQLite DBs remain in WAL mode, failing on read-only/NFS shares |
| **I-08** | **P1** | `m4d-format` / `m4d-viewer` | Path traversal via unvalidated `Manifest::packaged_segmentations[].relative_path` |
| **I-09** | **P1** | `m4d-viewer` / `m4d-app` | `PlaybackController::next_frame_wait()` unreachable; unbounded CPU/GPU spin on `PresentMode::Mailbox` |
| **I-10** | **P1** | `m4d-app` | `egui` keyboard zoom misaligns hit-testing; 2D/3D viewports render at 1× logical points on HiDPI |
| **I-11** | **P1** | `m4d-packaging` | Large-volume packaging OOMs across 3 phases and Mode B re-decodes full TIFF planes `gy`× per Z-slice |
| **I-12** | **P1** | `m4d-packaging` / `m4d-annotations` | ImageJ XY spacing 1000× off, OME unit/order gaps, MRC Mode 0 `Int8` decoded as `u8`, 4 GiB Classic TIFF export cap |
| **I-13** | **P1** | `m4d-vr` | 2-hand grab 180° flip, clipped virtual keyboard, overlay channel starvation, incomplete `PoseInput` finiteness checks |
| **I-14** | **P1** | `m4d-vr` (LAN security) | 64 MiB default WS message allocation (1 GiB LAN DoS), unbounded `event_tx`, per-connection-only PIN throttling |
| **I-15** | **P2** | `m4d-vr` (receiver / TLS) | Passthrough AR negotiation bugs, HEVC Level 4.0 ceiling, WebGL2 resource leaks, IPv6 URL/SAN & cert-churn bugs |
| **I-16** | **P2** | `m4d-render` (shaders / picking) | ISO lighting `NaN`, track sphere behind-camera depth wrap, `JitterMode::PerSample` hit offset, anisotropic label normals, `>12` LOD OOB, 64-probe hash cap |
| **I-17** | **P2** | `m4d-annotations` | `MorphOp::Close` erodes volume borders / erases 2D stacks; brute-force morphology lacks cancellation |
| **I-18** | **P2** | `m4d-viewer` / `m4d-app` | Tracks undo dangling `active_track_id` spin, minimized `0×0` config clobber, hidden decode errors, HardSwap black flash, swallowed errors |
| **I-19** | **P2** | `m4d-format` / `m4d-packaging` / `m4d-annotations` | Boundary validation gaps (panics / 1 GiB alloc), CSV BOM/self-parent bugs, TIFF truncation/`f16`, flood-fill bugs, Linux cgroup telemetry bug |
| **I-20** | **P3** | Workspace-wide | Minor UX, validation, and robustness edge cases |

---

## P0 — CI, Build & Platform Breakages

### I-01: GitHub Actions CI fails on Rust 1.100 and skips GPU/macOS/Windows coverage
- **Locations:** `.github/workflows/ci.yml`, `crates/m4d-render/tests/render_boundary/atlas_lifecycle.rs:208, 301`, `crates/m4d-render/tests/render_boundary/clip_and_focus.rs:353, 390`
- **Details:** `ci.yml` installs unpinned `dtolnay/rust-toolchain@stable` (Rust 1.100), failing with `clippy::chunks_exact_to_as_chunks` on four `.chunks_exact(4)` calls in `render_boundary`. CI also runs only on Linux (`ubuntu-24.04`), skipping all GPU/viewer/app/VR-controller tests (`m4d-render`, `m4d-viewer`, `m4d-app`, non-protocol `m4d-vr`) and never compiling macOS or Windows platform modules.
- **Impact:** All recent `dev` pushes are red on CI, while macOS/Windows regressions and GPU test failures go undetected.

### I-02: Windows Clippy fails on 28 untyped `std::mem::transmute` calls
- **Locations:** `crates/m4d-video-enc/src/mediafoundation_ffi.rs:211, 256, 270, 279, 288, 400`, `crates/m4d-video-enc/src/mediafoundation.rs:128–489` (22 sites)
- **Details:** Every COM vtable pointer load uses untyped `std::mem::transmute(*vt.add(N))`, triggering `clippy::missing_transmute_annotations` under `-D warnings`.
- **Impact:** `cargo clippy --workspace --all-targets -- -D warnings` fails unconditionally on Windows.

### I-03: `MediaFoundationEncoder` fails on async hardware MFTs, omits `CoInitializeEx`, marks COM `Send`; duplicate PTS on error
- **Locations:** `crates/m4d-video-enc/src/mediafoundation_ffi.rs:368–415`, `crates/m4d-video-enc/src/mediafoundation.rs:55–63, 76, 126–152, 491–552`, `crates/m4d-video-enc/src/videotoolbox.rs:455–474`
- **Details:**
  - `activate_sync_encoder` enumerates `MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER`, sorting locked asynchronous hardware MFTs first. `probe_mediafoundation_available()` falsely returns `true`, then synchronous `SetOutputType` fails with `MF_E_TRANSFORM_ASYNC_LOCKED` without falling back to a sync MFT.
  - `MfFns` never calls `CoInitializeEx` (failing with `CO_E_NOTINITIALIZED` on non-COM threads), and `unsafe impl Send for MediaFoundationEncoder` allows calling raw STA COM interfaces from another thread.
  - Both `MediaFoundationEncoder::encode_nv12` and `VideoToolboxEncoder::encode_nv12` omit incrementing `frame_index` when input was accepted but output failed/dropped, submitting duplicate PTS on the next frame.
- **Impact:** MediaFoundation encoding fails on Windows machines with registered Intel/AMD/NVIDIA hardware MFTs or on worker threads; transient errors produce non-monotonic PTS.

### I-04: `VaApiEncoder` writes wrong H.264 `pic_fields` and `vui_fields` bit offsets
- **Locations:** `crates/m4d-video-enc/src/vaapi.rs:443, 493` vs `crates/m4d-video-enc/src/vaapi_h264.rs:173–195`
- **Details:** In `libva` (`va/va_enc_h264.h`), `reference_pic_flag` spans bits `1..2`, `entropy_coding_mode_flag` is bit 3, `weighted_pred_flag` is bit 4, and `deblocking_filter_control_present_flag` is bit 9; in `vui_fields`, `fixed_frame_rate_flag` is bit 13. `vaapi.rs:493` (`u32::from(is_idr) | (1 << 1) | (1 << 2) | (1 << 4)`) leaves CAVLC (`0`), enables `weighted_pred_flag` (`1`), and disables deblocking control (`0`); line `443` (`(1 << 1) | (1 << 4)`) sets `log2_max_mv_length_horizontal = 2` instead of `fixed_frame_rate_flag = 1`.
- **Impact:** Contradicts the packed SPS/PPS, causing VA-API hardware drivers to reject encoding or emit undecodable bitstreams.

### I-05: macOS bundled `.app` cannot open `.m4d` datasets via Finder or Open dialog
- **Locations:** `packaging/macos/Info.plist:23–59`, `crates/m4d-app/src/dialogs.rs:101–113`, `crates/m4d-app/src/main.rs:359–373`
- **Details:** `Info.plist` registers `.m4d` as `com.apple.package` (`LSTypeIsPackage = true`), so AppKit treats `.m4d` bundles as files. `NativeDialogProvider::open_package` calls `rfd::FileDialog::pick_folder()`, which disables file selection without `setTreatsFilePackagesAsDirectories`, graying out all `.m4d` packages. `main.rs` only inspects `std::env::args_os().nth(1)` and handles neither macOS `application:openURLs:` Apple Events nor `-psn_*` launch flags.
- **Impact:** On bundled macOS `.app` builds, both Finder double-click/Dock drop and the Open dialog fail to open `.m4d` packages; only window drag-and-drop works.

### I-06: GPU readback error paths panic in `wgpu` (`BufferAccessError::NotMapped`)
- **Locations:** `crates/m4d-render/src/context.rs:266–283`, `crates/m4d-render/src/nv12.rs:454–468`, `crates/m4d-render/src/profiler.rs:99–116`
- **Details:** When `slice.map_async` invokes its callback with `Err` (or `device.poll` fails after transition back to `Idle`), all three functions unconditionally call `staging.unmap()`. In `wgpu-core 30`, `unmap()` on an `Idle` buffer emits an uncaptured validation error (`BufferAccessError::NotMapped`) and panics.
- **Impact:** Any readback failure (OOM, device loss, aborted map) crashes the app instead of returning `Err(RenderError::Readback)`.

---

## P1 — High (Data Integrity, Security, Performance & Core UX)

### I-07: Packaged and exported SQLite DBs stay in WAL mode, breaking read-only & NFS access
- **Locations:** `crates/m4d-annotations/src/labels.rs:76–78`, `crates/m4d-annotations/src/label_io.rs:69–103, 434–437`, `crates/m4d-annotations/src/tracks_io.rs:62–65`, `crates/m4d-packaging/src/pipeline_seg.rs:24–119`, `crates/m4d-viewer/src/annotations.rs:289–294`
- **Details:** `write_packaged_segmentation` opens `.m4d/labels/seg_*.sqlite` in WAL mode without resetting `PRAGMA journal_mode = DELETE`, and `save_sqlite_atomic` uses `rusqlite::backup::Backup`, which copies page 1 verbatim (retaining WAL header bytes `0x02, 0x02`). `import_sqlite` opens read-only without `immutable=1`, failing when SQLite tries to create/map `-shm` on read-only directories or NFS shares.
- **Impact:** Packaged segmentations silently vanish (`let _ = seg.import_sqlite(...)` at `annotations.rs:292`) and `.sqlite` imports fail on read-only/NFS storage; writable directories get `-wal`/`-shm` sidecars inside immutable `.m4d` packages.

### I-08: Path traversal via unvalidated `Manifest::packaged_segmentations[].relative_path`
- **Locations:** `crates/m4d-format/src/manifest.rs:144–147, 171–262`, `crates/m4d-viewer/src/annotations.rs:289–294`
- **Details:** `Manifest::validate()` does not validate `packaged_segmentations`. `self.package_dir.join(&pseg.relative_path)` replaces `package_dir` on absolute paths and allows `..` traversal.
- **Impact:** A crafted `.m4d` manifest can import arbitrary SQLite files from outside the package directory.

### I-09: Unbounded CPU/GPU spin on `PresentMode::Mailbox` during playback, packaging & fill
- **Locations:** `crates/m4d-viewer/src/session_render.rs:310–317`, `crates/m4d-app/src/app.rs:255–281`, `crates/m4d-app/src/app_viewer.rs:313–317`, `crates/m4d-app/src/app_shell.rs:216–217`, `crates/m4d-app/src/main.rs:54–58, 339–345`
- **Details:** `session_render.rs:310` unconditionally sets `needs_repaint = self.playback.is_playing() || ... || is_fill_running()`, and `app_shell.rs:216` does the same during import. `app.rs:256–258` short-circuits `next_repaint_wait()` to `1 ms` before reaching `playback().next_frame_wait(now)`, causing immediate `request_redraw()` loops on `PresentMode::Mailbox`.
- **Impact:** 100% main-thread CPU/GPU spin during low-FPS playback, packaging, and Connected Fill, competing directly with worker threads.

### I-10: Desktop UI HiDPI blurriness & `egui` keyboard zoom hit-test mismatch
- **Locations:** `crates/m4d-app/src/main.rs:143–157`, `crates/m4d-app/src/viewer_ui.rs:175–190`
- **Details:**
  - `main.rs:145` tessellates with `full_output.pixels_per_point` (`scale_factor * zoom_factor`), while `main.rs:156` passes `window.scale_factor()` to `egui_wgpu::ScreenDescriptor`, desyncing rendered UI from pointer coordinates after `Ctrl/Cmd +/-`.
  - `viewer_ui.rs:180–183` sizes all four offscreen targets in logical points without multiplying by `pixels_per_point`.
- **Impact:** Blurry 25%–44% pixel-count rendering and 1-LOD-coarser selection on Retina/HiDPI displays; broken UI clicks after `Ctrl/Cmd +/-`.

### I-11: Large-volume packaging OOMs and Mode B `gy`× TIFF re-decoding
- **Locations:** `crates/m4d-packaging/src/tiff_source.rs:436–456`, `crates/m4d-packaging/src/hierarchy.rs:236–292, 485–642`, `crates/m4d-packaging/src/background_flood.rs:108–123`, `crates/m4d-packaging/src/pipeline_seg.rs:49–95`, `crates/m4d-format/src/package.rs:506`
- **Details:**
  - `TiffSource::read_band_f32` decodes the full 2D plane on every Mode B Y-band call (`gy`× redundant decompression across Rayon workers, defeating Mode B's memory cap).
  - `build_mask_for_volume` loads up to 64 full `f32` Z-planes concurrently; `build_coarse_level` buffers every encoded brick of a coarse level in memory (and calls uncached `File::open` per child brick); `write_packaged_segmentation` buffers all non-zero chunks for a 3D timepoint in one `HashMap`.
- **Impact:** OOM and severe I/O amplification when packaging large volumes even with Mode B and tight `ram_budget_bytes`.

### I-12: Microscopy source metadata, channel-order, MRC `Int8`, and 4 GiB TIFF export bugs
- **Locations:** `crates/m4d-packaging/src/tiff_meta.rs:126–163, 228–245`, `crates/m4d-packaging/src/tiff_source.rs:290–323`, `crates/m4d-packaging/src/mrc_source.rs:348–353`, `crates/m4d-annotations/src/export_tiff.rs:41–52`
- **Details:**
  - ImageJ TIFFs with `ResolutionUnit = 1` scale only Z (`[x, y, z * mult]`), leaving XY off by 1000× for `nm`/`mm`; `parse_unit_str`/`unit_to_um_multiplier` omit `Å`/`cm`; OME-TIFF applies `PhysicalSizeXUnit` to Y/Z, ignores `TimeIncrementUnit`, and does not reject `inf`.
  - Multi-file multi-page TIFF sequences hardcode `XYCZT` (`zi * c + ch`), ignoring OME `DimensionOrder`.
  - `MrcMode::Int8` (MRC2014 Mode 0, signed `i8`) decodes bytes as unsigned `u8`.
  - `export_labels_tiff_16bit` uses uncompressed Classic 32-bit TIFF (`TiffEncoder::new`), overflowing 32-bit offsets above 4 GiB.
- **Impact:** Silent physical-scale corruption, scrambled channels/Z-slices, wrapped negative MRC intensities, and export failure on large 3D stacks.

### I-13: VR 2-hand grab 180° flip, clipped keyboard, overlay starvation & `PoseInput` finiteness
- **Locations:** `crates/m4d-vr/src/rig.rs:405–422`, `crates/m4d-vr/src/menu/mod.rs:311–316`, `crates/m4d-app/src/vr_ui.rs:402–405`, `crates/m4d-vr/src/lib.rs:329–333, 600–610`, `crates/m4d-vr/src/lan/server.rs:425`, `crates/m4d-vr/src/lan/protocol.rs:78–135`, `crates/m4d-vr/src/input.rs:88–95`, `crates/m4d-vr/src/slice.rs:144–150`
- **Details:**
  - `DatasetRig` integrates axial twist incrementally along the path but computes `total_swing` geodesically from `start_axis_room`, flipping 180° near a half-turn and introducing spherical-holonomy drift.
  - `VrMenuSurface` lays out `draw_ui(ui)` and `kb.show(ui)` sequentially inside a single non-scrolling `CentralPanel` (`512×640 pt`); fixed menu content (~502–532 pt) clips the bottom rows of the 194–216 pt virtual keyboard off the texture.
  - ~125 Hz uncoalesced `SceneOverlay` packets share `bounded(8)` `out_tx` with stereo/menu frames, filling the queue under Wi-Fi jitter and triggering stereo frame drops + IDR storms.
  - `PoseInput` validates `.is_finite()` only on `head_pos`/`head_rot`, not on `hands`/`eyes`/thumbsticks; `Inf` quaternions panic in debug (`normalize()`), and `Inf` thumbsticks permanently poison `VrSliceRig.origin_room`.
- **Impact:** Disorienting 180° dataset flips, unusable bottom keyboard rows, congestion-amplifying frame drops, and client-triggerable debug panics / poisoned slice state.

### I-14: VR LAN DoS / memory exhaustion & unthrottled parallel PIN brute-forcing
- **Locations:** `crates/m4d-vr/src/lan/server.rs:18–20, 159, 412, 468–480, 550`
- **Details:** `tungstenite::accept` uses default `WebSocketConfig` (`64 MiB` max message size) even though the largest valid client message is 289 bytes (up to 1 GiB across 16 unauthenticated connections); `event_tx` is unbounded; `BAD_PIN_DELAY` (500 ms) is per-thread only with no global lockout/backoff.
- **Impact:** Unauthenticated LAN memory-exhaustion DoS, slot starvation, and ~32 guesses/sec parallel PIN brute-force against the 6-digit PIN.

---

## P2 — Medium (VR Receiver, Shaders, Viewer State & Validation)

### I-15: VR Passthrough AR negotiation, WebCodecs HEVC level, WebGL2 leaks & IPv6/TLS bugs
- **Locations:** `crates/m4d-vr/src/lib.rs:292–304`, `crates/m4d-vr/receiver/app.js:18, 115–123, 148–165, 236–243`, `crates/m4d-vr/receiver/decode.js:8, 90–156, 188–191, 301–348`, `crates/m4d-vr/src/lan/server.rs:138–149`, `crates/m4d-vr/src/lan/tls.rs:11–29`
- **Details:**
  - Host ignores `caps.supports_ar`; receiver never resets `isArMode` on XR end; `requestModeSwitch` runs inside `ws.onmessage` without transient user activation (ejecting headsets to 2D).
  - `HEVC_CODEC` hardcodes Level 4.0 (`hvc1.1.6.L120.90`, 1080p@30) for 2K–4K VR stereo; decode errors loop on `RequestIdr` without codec fallback; `decodeServerMessage` lacks bounds checks; worker alpha errors leave `awaitingOutput = true` (spurious watchdog reset).
  - `XrGlRenderer::dispose()` is never called on XR session end or disconnect, leaking WebGL2 textures/VAOs.
  - IPv6 URLs omit `[...]` brackets; explicit non-loopback `bind_addr` is overridden by `primary_lan_ip()`; `tls.rs` omits `::1` SAN and keys cached certs on rotating link-local/privacy IPv6 addresses.

### I-16: Shader `NaN`, depth wrap, jitter offset, anisotropic normals, `>12` LOD OOB & hash cap
- **Locations:** `crates/m4d-render/src/shaders/volume_snippets.rs:91–98, 209–226`, `crates/m4d-render/src/shaders/mod.rs:36, 298`, `crates/m4d-render/src/tracks_gpu.rs:117–130`, `crates/m4d-render/src/shaders/volume_iso.rs:39–326`, `crates/m4d-render/src/shaders/volume_mip.rs:262`, `crates/m4d-render/src/renderer.rs:387`, `crates/m4d-render/src/render_volume.rs:70`, `crates/m4d-render/src/atlas.rs:449–462, 553–555`, `crates/m4d-render/src/picking_volume.rs:155–173`
- **Details:**
  - `normalize(ldir - rd)` and zero light dirs produce `NaN` in ISO specular (missing `diff > 0.0` gate); `pow(0.0, inv_gamma)` is unguarded.
  - Track sphere fragment depth wraps to `1.0` when its front hemisphere protrudes behind the camera (`clip.w <= 0.0`).
  - `JitterMode::PerSample` stores unjittered `t` instead of `sample_t` in single-channel ISO and MIP+label.
  - `label_surface_shade_wgsl` omits dividing finite-difference gradients by `level_rel_scale[label_lod]` (2×–4× Z-normal skew on anisotropic pyramids); `levels.len() > MAX_LOD_LEVELS (12)` indexes `[_; 12]` uniform arrays out of bounds.
  - GPU page-table lookup aborts at 64 linear probes (50% load); `ScalarAtlas` pushes deferred bricks to the MRU end of `lru`; minor GPU-vs-CPU picking mismatches (`iso_low > iso_high`, front section planes, 16-channel 3D cap).

### I-17: `MorphOp::Close` erodes volume borders / erases 2D stacks & lacks cancellation
- **Locations:** `crates/m4d-annotations/src/morphology.rs:83–99, 321–334, 396–419`
- **Details:** `run_erode` marks voxels with out-of-bounds neighbors as background (`keep = false`), violating `A ⊆ Close(A)` on boundary faces and deleting 100% of labels in single-slice (`nz == 1`) or thin (`nz <= 2r`) stacks. Brute-force `O(V × r³)` scans up to `r = 64` have no cancellation check.

### I-18: Tracks undo spin, minimized-window config clobber, silent decode/commit errors & HardSwap flicker
- **Locations:** `crates/m4d-app/src/app_actions.rs:77–116, 312`, `crates/m4d-app/src/app_keyboard.rs:115–145`, `crates/m4d-app/src/tracks_ui.rs:268–280`, `crates/m4d-viewer/src/session.rs:559–568`, `crates/m4d-app/src/main.rs:112–123`, `crates/m4d-viewer/src/brick_cache.rs:171–184`, `crates/m4d-viewer/src/residency_gpu.rs:183–189`, `crates/m4d-viewer/src/annotations_edit.rs:104–127`, `crates/m4d-app/src/app_shell.rs:81–219`
- **Details:**
  - Tracks Undo/Redo does not reconcile `active_track_id` (leaving a permanent 15 Hz Volume3D pulse spin after undoing creation) and `Ctrl+Z` is not blocked during active track drags.
  - Minimized (`0×0`) resize configures a `1×1` swapchain and overwrites `settings.json` window size to `640×480`.
  - `failed_bricks`/`last_decode_error` are never displayed in UI and `CachedPayload::Failed` is never cleared on 1-timepoint datasets.
  - Residency HardSwap clears the GPU page table to `&[]` before multi-frame budgeted uploads finish, causing solid-black viewport flashes.
  - `finish_seg_stroke` SQLite commit errors leave uncommitted voxels in `LabelAtlas`; `resize_atlas_budget` errors are discarded after persisting `settings.json`; `status_error` is not drawn while the Import Wizard is open.

### I-19: Boundary validation, TIFF/CSV/flood-fill & Linux cgroup telemetry gaps
- **Locations:** `crates/m4d-format/src/manifest.rs:102–105, 247–260, 340`, `crates/m4d-format/src/package.rs:179, 207`, `crates/m4d-format/src/index.rs:245–256`, `crates/m4d-annotations/src/label_io.rs:503–520`, `crates/m4d-packaging/src/tiff_source.rs:469–520`, `crates/m4d-packaging/src/pipeline_types.rs:25`, `crates/m4d-packaging/src/pipeline_seg.rs:60`, `crates/m4d-annotations/src/tracks_csv.rs:28–32, 63–66, 118–121`, `crates/m4d-packaging/src/background_flood.rs:93–100, 148–150, 220`, `crates/m4d-format/src/os.rs:145–156`, `crates/m4d-format/src/telemetry.rs:196–207`
- **Details:**
  - `Manifest::validate()` omits `package_range[0] <= package_range[1]` (panics in `source_to_package`), `dimensions_xyz` overflow (panics in `brick_count`), and `auto_contrast_window` unchecked sum; `PackageReader` allocates up to 1 GiB before checking shard size; `IndexReader::open` omits header geometry/shard/kind-3 validation; `SegmentationStore::import_sqlite` doesn't validate `(lod, bx, by, bz)` bounds (allowing `u32` overflow panics).
  - `count_ifds` silently truncates corrupt TIFFs; `f16` TIFFs fail mid-packaging; `PackagingWarning::NonfiniteReplacements` is never emitted; multi-channel seg TIFF drops channels `>= 1`.
  - Track CSV import rejects UTF-8 BOM headers, fails on self-parenting root tracks (`parent_id == track_id`), and coerces invalid `z` text to `0.0`.
  - `background_flood` forces `seed_from_border = true` when interior seeds combine with `remove_nonfinite`, uses hardcoded `1e-4` absolute tolerance, and does not dilate interior non-finite voxels.
  - Linux cgroup telemetry clamps `available_bytes` to cgroup limits while keeping host `total_bytes`, reporting `host_total - cgroup_avail` as "used".

---

## P3 — Low (Minor Edge Cases & Polish)

### I-20: Minor cross-crate edge cases
- **`m4d-app`:** `format_compact_scientific` loops infinitely for `f64 >= 1.795e308` (`intensity_window.rs:129–163`); `TrackTool::Edit` commits twice per drag (`viewer_input.rs:255, 498`; `viewer_ui.rs:144`); locked track buttons remain enabled (`tracks_ui.rs:193–213`); 2D `ExpandShrink` on empty background still mutates the active label; `default_filtering`/`show_crosshairs` aren't saved back to `config`; releasing Focus drag over floating chrome leaves egui drag temp state until next frame off chrome; `seg_ui.rs:397` hardcodes `"µm"`; `vr_ui.rs:307` displays 0-based timepoints.
- **`m4d-annotations` / `m4d-packaging` / `m4d-format` / `m4d-vr`:** Store-layer `locked` guard omitted in `delete_label`, `clear_label_at_t`, `delete_track`, and `TracksStore::undo`/`redo`; `append_shard_bytes` leaves dirty buffer on partial error; huge `dilation_radius` loops without clamping to grid bounds; `extract_xml_attr` ignores single-quoted XML attributes; `existing_ancestor` probes `/` for relative nonexistent paths; `apply_brush_stroke` passes unchanged chunks to `apply_l0_edits`; `zstd-worker.js` caches a trapped WASM instance after `panic = "abort"` and omits `expectedLen <= i32::MAX`.
