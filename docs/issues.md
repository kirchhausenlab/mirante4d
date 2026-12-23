# Open Issues

Verified open problems on `dev` (audited at `eb20fb3`, refined through two rounds of independent adversarial audits after commit `98b0708`; `main` (`e832c2f`, package version `0.2.0`) is 3 commits ahead of tag `v0.2.0`). Historical state-machine issues `#1`–`#14`, documentation drift, and >700-LOC module debt have already been resolved.

## Summary

| ID | Priority | Crate / Area | Summary |
| --- | --- | --- | --- |
| **I-01** | **P0** | CI / `m4d-render` tests | GitHub Actions CI fails on Rust 1.100 (`chunks_exact_to_as_chunks`); multi-OS/GPU CI expansion tracked as P1 follow-up |
| **I-02** | **P0** | `m4d-video-enc` (Windows) | 28 untyped `transmute` calls fail `cargo clippy -- -D warnings` on Windows (blocks Windows CI) |
| **I-03** | **P0** | `m4d-video-enc` (Windows/macOS) | `MediaFoundationEncoder` fails on locked async HW MFTs, omits `CoInitializeEx`, marks COM `Send`; duplicate PTS on error (MF & VT) |
| **I-04** | **P0** | `m4d-video-enc` (Linux) | `VaApiEncoder` has wrong H.264 `pic_fields`/`vui_fields` bit offsets, wrong `FRAMERATE` enum (`3` = AIR), and wrong `va_reserved` sizes |
| **I-05** | **P0** | `m4d-app` / macOS bundle | Bundled macOS `.app` cannot open `.m4d` datasets via Finder or Open dialog |
| **I-06** | **P1** | `m4d-render` | Calling `Buffer::unmap()` after `map_async` error panics in `wgpu` (`BufferAccessError::NotMapped`) |
| **I-07** | **P1** | `m4d-annotations` / `m4d-packaging` | Packaged & exported SQLite DBs remain in WAL mode, failing on read-only/NFS shares |
| **I-08** | **P1** | `m4d-format` / `m4d-viewer` | Path traversal & symlink escape via unvalidated `Manifest::packaged_segmentations[].relative_path` |
| **I-09** | **P1** | `m4d-viewer` / `m4d-app` | Unbounded CPU/GPU spin on `PresentMode::Mailbox` during playback, fill, import, and residency prefetch |
| **I-10** | **P1** | `m4d-app` | `egui` keyboard zoom misaligns hit-testing; 2D/3D viewports render at 1× logical points on HiDPI |
| **I-11** | **P1** | `m4d-packaging` | Large-volume packaging OOMs across 3 phases and Mode B re-decodes full TIFF planes `gy`× per Z-slice |
| **I-12** | **P1** | `m4d-packaging` / `m4d-annotations` | ImageJ XY spacing 1000× off, OME unit/order gaps, MRC Mode 0 `Int8` decoded as `u8`, 4 GiB Classic TIFF export cap |
| **I-13** | **P1** | `m4d-vr` | 2-hand grab 180° flip, clipped virtual keyboard, overlay channel starvation, incomplete `PoseInput` finiteness checks |
| **I-14** | **P1** | `m4d-vr` (LAN security) | 64 MiB default WS message allocation (1 GiB LAN DoS), unbounded `event_tx`, per-connection-only PIN throttling |
| **I-17** | **P1** | `m4d-annotations` | `MorphOp::Close`/`Erode`/`Open` erase volume borders / 2D stacks, violate `A ⊆ Close(A)`, and freeze the UI thread synchronously |
| **I-15** | **P2** | `m4d-vr` (receiver / TLS) | Passthrough AR negotiation bugs, HEVC Level 4.0 ceiling, WebGL2 resource leaks, IPv6 URL/SAN & cert-churn bugs |
| **I-16** | **P2** | `m4d-render` (shaders / picking) | ISO lighting `NaN`, track sphere behind-camera depth wrap, `JitterMode::PerSample` hit offset, anisotropic label normals, `>12` LOD OOB, 64-probe hash cap |
| **I-18** | **P2** | `m4d-viewer` / `m4d-app` | Tracks undo dangling `active_track_id` spin, minimized `0×0` config clobber, hidden decode errors, HardSwap black flash, swallowed errors |
| **I-19** | **P2** | `m4d-format` / `m4d-packaging` / `m4d-annotations` | Boundary validation gaps (panics / 1 GiB alloc), CSV BOM/self-parent bugs, TIFF truncation/`f16`, flood-fill bugs, Linux cgroup telemetry bug |
| **I-20** | **P3** | Workspace-wide | Minor UX, validation, and robustness edge cases |

---

## P0 — CI, Build & Platform Breakages

### I-01: GitHub Actions CI fails on Rust 1.100 and lacks multi-OS/GPU coverage
- **Locations:** `.github/workflows/ci.yml`, `.github/workflows/release.yml`, `crates/m4d-render/tests/render_boundary/atlas_lifecycle.rs:208, 301`, `crates/m4d-render/tests/render_boundary/clip_and_focus.rs:353, 390`
- **Details:** `ci.yml` (and `release.yml`, which runs zero tests) installs unpinned `dtolnay/rust-toolchain@stable` (Rust 1.100), failing with `clippy::chunks_exact_to_as_chunks` on the four `.chunks_exact(4)` calls in `render_boundary`. CI runs only on Linux (`ubuntu-24.04`), skipping all GPU/viewer/app/VR-controller tests (`m4d-render`, `m4d-viewer`, `m4d-app`, non-protocol `m4d-vr`) and never compiling macOS or Windows platform modules.
- **Fix & Perf Guardrails:**
  - **P0 (immediate):** Replace the four `.chunks_exact(4)` sites with `.as_chunks::<4>().0` and pin the CI toolchain (or update intentionally with `rust-version`).
  - **P1 (follow-up):** Keep a fast CPU check/clippy/non-GPU test matrix across Linux/macOS/Windows separate from any validated Mesa Lavapipe GPU job so CI stays fast and non-flaky.

### I-02: Windows Clippy fails on 28 untyped `std::mem::transmute` calls
- **Locations:** `crates/m4d-video-enc/src/mediafoundation_ffi.rs:211, 256, 270, 279, 288, 400`, `crates/m4d-video-enc/src/mediafoundation.rs:128–489` (22 sites)
- **Details:** Every COM vtable pointer load uses untyped `std::mem::transmute(*vt.add(N))`, triggering `clippy::missing_transmute_annotations` under `-D warnings`. `cargo build` and `release.yml` succeed on Windows, so this specifically blocks enabling Windows `cargo clippy -- -D warnings` in `I-01`.
- **Fix:** Add explicit `transmute::<*const c_void, ...>` annotations at all 28 sites.

### I-03: `MediaFoundationEncoder` fails on async hardware MFTs, omits `CoInitializeEx`, marks COM `Send`; duplicate PTS on error
- **Locations:** `crates/m4d-video-enc/src/mediafoundation_ffi.rs:368–415`, `crates/m4d-video-enc/src/mediafoundation.rs:55–63, 76, 126–152, 491–552`, `crates/m4d-video-enc/src/videotoolbox.rs:435–474`
- **Details:**
  - `activate_sync_encoder` enumerates `MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER`, sorting locked asynchronous hardware MFTs first. `probe_mediafoundation_available()` falsely returns `true` (never validating type negotiation), then synchronous `SetOutputType` fails with `MF_E_TRANSFORM_ASYNC_LOCKED` without trying subsequent MFTs.
  - `MfFns` never calls `CoInitializeEx` (failing with `CO_E_NOTINITIALIZED` on non-COM threads), and `unsafe impl Send for MediaFoundationEncoder` allows calling raw STA COM interfaces from another thread.
  - `MediaFoundationEncoder::encode_nv12` and `VideoToolboxEncoder::encode_nv12` (including `videotoolbox.rs:435–454` when `st1 == 0 && st2 != 0`) fail to increment `frame_index` when input was accepted but output failed/dropped, submitting duplicate PTS on the next frame.
- **Fix & Guardrails:**
  - **HW-encode decision:** Dropping `MFT_ENUM_FLAG_HARDWARE` sacrifices hardware encode on Windows AMD/Intel GPUs (falling back to CPU SW H.264, and SW HEVC is often absent). Either implement async MFT support (`MF_TRANSFORM_ASYNC_UNLOCK` + `IMFMediaEventGenerator`) or explicitly treat MF as sync-only fallback and iterate all enumerated activates until `SetOutputType`/`SetInputType` succeeds.
  - Because `VideoEncoder: Send` (`m4d-video-enc/src/lib.rs:128`) and Windows `winit`/`rfd` initializes the UI thread as STA (where `CoInitializeEx(COINIT_MULTITHREADED)` returns `RPC_E_CHANGED_MODE`), constructing COM MFTs on the calling thread inside a `Send` struct is unsound. Always drive `MediaFoundationEncoder` on a dedicated MTA worker thread (removing `unsafe impl Send` on raw COM pointers), and never call `CoUninitialize()` when `CoInitializeEx` returns `RPC_E_CHANGED_MODE` (only for `S_OK`/`S_FALSE`, e.g., in `probe_mediafoundation_available()`).
  - Increment `frame_index` immediately after input submission succeeds (MF `proc_in >= 0`, VT `st1 == 0`).

### I-04: `VaApiEncoder` H.264 bitfield offsets, `FRAMERATE` enum value, and `va_reserved` struct sizes mismatch `libva`
- **Locations:** `crates/m4d-video-enc/src/vaapi.rs:441, 443, 493, 567`, `crates/m4d-video-enc/src/vaapi_ffi.rs:47, 99, 144, 169, 220, 263, 272` vs `crates/m4d-video-enc/src/vaapi_h264.rs:173–195`
- **Details:** Verified against upstream `intel/libva` (`va/va.h`, `va/va_enc_h264.h`):
  - `vaapi.rs:493`: `pic_fields` (`u32::from(is_idr) | (1 << 1) | (1 << 2) | (1 << 4)`) sets 2-bit `reference_pic_flag` (bits `1..2`) to `3` instead of `1`, leaves `entropy_coding_mode_flag` (bit 3) as CAVLC (`0`, contradicting packed CABAC PPS), enables `weighted_pred_flag` (bit 4, contradicting PPS), and leaves `deblocking_filter_control_present_flag` (bit 9) `0` (correct: `u32::from(is_idr) | (1 << 1) | (1 << 3) | (1 << 9)`).
  - `vaapi.rs:443`: `vui_fields` (`(1 << 1) | (1 << 4)`) sets `log2_max_mv_length_horizontal = 2` instead of `fixed_frame_rate_flag = 1` (bit 13; correct: `(1 << 1) | (1 << 13)`). Also `seq_fields` at line `441` writes `(2 << 4)` rather than `(1 << 5)` (same bit 5 = `direct_8x8_inference_flag`).
  - `vaapi_ffi.rs:47`: `VA_ENC_MISC_PARAMETER_TYPE_FRAMERATE = 3`, but in `va/va.h`, `VAEncMiscParameterTypeFrameRate = 0` and **`3` is `VAEncMiscParameterTypeAIR`** (Adaptive Intra Refresh) — framerate structs are submitted disguised as AIR parameters.
  - `vaapi_ffi.rs:99`: `VaCodedBufferSegment` declares `va_reserved: [usize; 4]` (64 B struct on 64-bit) instead of `uint32_t va_reserved[VA_PADDING_LOW]` (`[c_uint; 4]` = 48 B struct), so `let seg = &*cur;` over driver-mapped memory at `vaapi.rs:567` forms an oversized Rust reference (UB near page boundaries).
  - `vaapi_ffi.rs:263, 272`: `VaEncMiscRateControl` and `VaEncMiscFrameRate` declare `va_reserved: [c_uint; 2]` instead of `VA_PADDING_LOW = 4` (`[c_uint; 4]`, **8 bytes too short** — drivers can reject or read OOB).
  - `vaapi_ffi.rs:144, 169, 220`: `VaEncSeqParamH264`, `VaEncPicParamH264`, and `VaEncSliceParamH264` declare `va_reserved: [c_uint; 8]` instead of `[c_uint; 4]` (**16 bytes too large**).
- **Impact:** VA-API hardware drivers reject encoding or emit undecodable bitstreams / hit ABI mismatches.

### I-05: macOS bundled `.app` cannot open `.m4d` datasets via Finder or Open dialog
- **Locations:** `packaging/macos/Info.plist:23–59`, `crates/m4d-app/src/dialogs.rs:101–113`, `crates/m4d-app/src/main.rs:359–373`
- **Details:** `Info.plist` registers `.m4d` as `com.apple.package` (`LSTypeIsPackage = true`), so AppKit treats `.m4d` bundles as files. `NativeDialogProvider::open_package` calls `rfd::FileDialog::pick_folder()`, which disables file selection and grays out `.m4d` bundles. `main.rs` only inspects `std::env::args_os().nth(1)` and handles neither macOS `application:openURLs:` Apple Events nor `-psn_*` launch flags.
- **Fix & Guardrails:**
  - Use `rfd 0.18.0`'s existing `#[cfg(target_os = "macos")] FileDialog::pick_file_or_folder()` + `.add_filter("Mirante4D Package", &["m4d"])` — works for both bundled `.app` (package/file) and dev builds (folder). AppKit `allowedFileTypes` only filters files/packages (plain non-`.m4d` folders remain selectable and are already rejected by `open_package` validation). Do **not** use `setTreatsFilePackagesAsDirectories(true)`, which lets users descend inside `.m4d` internals.
  - `winit 0.30.13` has zero `application:openURLs:` support and explicitly documents registering a custom Cocoa `NSApplicationDelegate` (via `objc2-app-kit`) forwarding `UserEvent::OpenPackage(PathBuf)` via `EventLoopProxy`. Note `m4d-app` inherits workspace `unsafe_code = "forbid"`, so isolate any delegate FFI with `unsafe_code = "deny"` or a tiny macOS helper crate (and update `docs/architecture.md:31` when doing so).
  - Filter out `-psn_*` (and `-`-prefixed) launch flags in `main.rs:360`.

---

## P1 — High (Data Integrity, Security, Performance & Core UX)

### I-06: GPU readback error paths panic in `wgpu` (`BufferAccessError::NotMapped`)
- **Locations:** `crates/m4d-render/src/context.rs:266–283`, `crates/m4d-render/src/nv12.rs:454–468`, `crates/m4d-render/src/profiler.rs:99–116`
- **Details:** Recalibrated P0 → P1 (only triggers on GPU OOM, device loss, or aborted map). When `slice.map_async` invokes its callback with `Err` (or `device.poll` fails after transitioning back to `Idle`), all three functions unconditionally call `staging.unmap()`. In `wgpu-core 30`, `unmap()` on an `Idle` buffer emits an uncaptured validation error (`BufferAccessError::NotMapped`) and panics.
- **Fix Guardrail (3-state `wgpu-core` model):**
  - `Idle` (`rx.recv()` returned `Ok(Err(_))` or `Err(_)`): **must not** call `unmap()`.
  - `Active` (`get_mapped_range()` returned `Err(_)` after `Ok(Ok(()))`): **must** still call `unmap()`.
  - `Waiting` (`device.poll` returned `Err(_)`): on reused staging rings (`nv12.rs`, `profiler.rs`), check `rx.try_recv()` and call `unmap()` only if `Err(TryRecvError::Empty)` or `Ok(Ok(()))` (never on `Err(TryRecvError::Disconnected)`) so the buffer is not wedged in `Waiting` on the next frame (the local `staging` buffer in `context.rs` drops immediately on return). Note that on device loss, `wgpu-core`'s `device.check_is_valid()` still errors if `unmap()` is called.

### I-07: Packaged and exported SQLite DBs stay in WAL mode, breaking read-only & NFS access
- **Locations:** `crates/m4d-annotations/src/labels.rs:76–78`, `crates/m4d-annotations/src/label_io.rs:69–103, 434–437`, `crates/m4d-annotations/src/tracks_io.rs:62–65`, `crates/m4d-annotations/src/tracks.rs:657`, `crates/m4d-packaging/src/pipeline_seg.rs:22–119`, `crates/m4d-viewer/src/annotations.rs:289–294`
- **Details:** `write_packaged_segmentation` creates `.m4d/labels/seg_*.sqlite` in WAL mode without switching back to `DELETE`, and `save_sqlite_atomic` uses `rusqlite::backup::Backup`, which copies page 1 verbatim (retaining WAL header bytes `0x02, 0x02`). `import_sqlite` opens read-only without `immutable=1`, failing when SQLite tries to create/map `-shm` on read-only directories or NFS shares; `annotations.rs:292` silently drops the error (`let _ =`).
- **Fix & Perf/Data-Loss Guardrails:**
  - **Keep live session DBs in WAL** (`synchronous = NORMAL`) for interactive brush/undo speed.
  - Only finalize distribution artifacts: use `VACUUM INTO` (writes a fresh `DELETE`-mode DB without opening WAL on `dst`) or convert in local temp before moving — running `PRAGMA journal_mode = DELETE;` on `tmp_path` inside `destination.parent()` triggers `sqlite3PagerOpenWal`, temporarily creating `-wal`/`-shm` on the destination share and still failing on NFS/FUSE. For packaged segmentations, expose a public finalize method on `SegmentationStore` (`conn` is private) for `pipeline_seg.rs:35` that runs `PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE;` before drop.
  - Do **not** unconditionally pass `immutable=1` in `import_sqlite` (silently ignores uncheckpointed `-wal` sidecars on writable user files). Try normal read-only open first; fall back to `OpenFlags::SQLITE_OPEN_URI` with a cross-platform percent-encoded `file:...?immutable=1` URI (handling Windows `file:///C:/...` drives, UNC `file://server/share/...`, and `%`/`?`/`#` encoding) only on read-only/IO error when no non-empty `-wal` sidecar exists. Surface errors from `annotations.rs:292`.

### I-08: Path traversal and symlink escape via `Manifest::packaged_segmentations[].relative_path`
- **Locations:** `crates/m4d-format/src/manifest.rs:144–147, 171–262`, `crates/m4d-viewer/src/annotations.rs:289–294`
- **Details:** `Manifest::validate()` does not validate `packaged_segmentations`. `self.package_dir.join(&pseg.relative_path)` replaces `package_dir` on absolute paths and allows `..` traversal or symlink escapes.
- **Fix Guardrails:** In `Manifest::validate()`, reject empty/blank `label`, backslashes `\`, Windows drive prefixes (`Component::Prefix`), `RootDir`, `CurDir`, and `ParentDir` (require non-empty `Component::Normal(_)` segments, under `labels/` per `docs/format.md`). At load time in `annotations.rs:289–294`, verify `canonicalize()` containment inside `package_dir.canonicalize()` to defeat symlinks.

### I-09: Unbounded CPU/GPU spin on `PresentMode::Mailbox` during playback, fill, import & prefetch
- **Locations:** `crates/m4d-viewer/src/session_render.rs:310–317`, `crates/m4d-viewer/src/playback.rs:282`, `crates/m4d-viewer/src/session.rs:140, 567`, `crates/m4d-app/src/app.rs:255–281`, `crates/m4d-app/src/app_viewer.rs:313–317`, `crates/m4d-app/src/app_shell.rs:216–217`, `crates/m4d-app/src/main.rs:54–58, 339–345`
- **Details:** `session_render.rs:310–317` sets `needs_repaint = true` unconditionally whenever `self.playback.is_playing()`, `self.residency.has_pending_work()`, `pub_report.tail_warming`, or `is_fill_running()`, and `app_shell.rs:216–217` sets it during active import (`import_active || still_running`). `app.rs:256–258` short-circuits `next_repaint_wait()` to `1 ms` before reaching `playback().next_frame_wait(now)`, causing immediate `request_redraw()` loops on `PresentMode::Mailbox`. In addition, `main.rs:340` fires immediate `request_redraw()` whenever `wait <= 2 ms` while `playback.rs:282`, `session.rs:140` (`motion_settle_wait`), and `session.rs:567` (`track_pulse_wait`) clamp waits with `.max(1 ms)` — causing tight 2 ms spin bursts before every playback frame, settle, and 66 ms track pulse. *(Note: `app_shell.rs:217`'s `self.session.is_some()` only fires on the single transition frame after opening a finished package, not while idle.)*
- **Fix & Perf Guardrails:**
  - Return `Duration::ZERO` only for immediate `needs_repaint`, return exact `saturating_duration_since(now)` without `.max(1 ms)` for timed waits, and call immediate `request_redraw()` in `main.rs:340` only when `wait.is_zero()`.
  - Evaluate `PresentMode::AutoVsync`/`Fifo` cautiously across all OSes: `Fifo` can stall during interactive resizes on Linux X11/Wayland (especially NVIDIA) and adds 1–2 frames of latency, whereas `Mailbox` stops spinning once `needs_repaint` and the 2 ms spin-burst are fixed.
  - Separate immediate dirty redraws from timed/event-driven wakes (rely on `PlaybackController::next_frame_wait(now)` for playback, `EventLoopProxy` wakeups or bounded 16–33 ms progress polling for fill/packaging, keeping multi-frame GPU upload bursts responsive). Preserve or migrate the 17+ settle loops across `m4d-viewer/tests/viewer_boundary/*` and `m4d-bench/bench_render.rs:42` that poll until `!rep.needs_repaint`.

### I-10: Desktop UI HiDPI blurriness & `egui` keyboard zoom hit-test mismatch
- **Locations:** `crates/m4d-app/src/main.rs:143–157`, `crates/m4d-app/src/viewer_ui.rs:175–190`, `crates/m4d-app/src/viewer_input.rs:90–146, 165–166, 212–213, 232–233, 287, 322–327`, `crates/m4d-app/src/viewer_overlays.rs:26, 175–190, 218, 364`
- **Details:**
  - `main.rs:145` tessellates with `full_output.pixels_per_point` (`scale_factor * zoom_factor`), while `main.rs:156` passes `window.scale_factor()` to `egui_wgpu::ScreenDescriptor`, desyncing rendered UI from pointer coordinates after `Ctrl/Cmd +/-` (1-line zero-risk fix).
  - `viewer_ui.rs:180–183` sizes all four offscreen targets in logical points without multiplying by `pixels_per_point`, rendering at 25%–44% native pixels (and 1 LOD coarser) on 1.5×–2× Retina/HiDPI displays.
- **Fix & Perf/Regression Guardrails:**
  - **Picking & calibration invariant:** Keep `[full_w, full_h]` in **logical egui points** for all UI overlays, picking, focus handles, scale bars, and brush cursors — scaling `full_w`/`full_h` to physical pixels breaks 2D/3D scale bar calibration and brush cursor size by 2× in `viewer_overlays.rs` and halves track pick radii in `viewer_input.rs`. Multiply **only** `out.viewports` (`[px_w, px_h]`, clamped to `gpu.capabilities.max_texture_dimension_2d`) by `pixels_per_point`.
  - **3D raymarching regression trap:** Scaling `Volume3D` by `2×` means **4× fragment rays**, **4× RGBA8+depth VRAM**, and up to **8× brick demand** (1 LOD finer). Scale 2D slices at native DPI, and benchmark `Volume3D` HiDPI scaling with `m4d-bench` plus HiDPI-aware interactive `motion_scale`.

### I-11: Large-volume packaging OOMs and Mode B `gy`× TIFF re-decoding
- **Locations:** `crates/m4d-packaging/src/tiff_source.rs:436–456`, `crates/m4d-packaging/src/hierarchy.rs:236–292, 485–642`, `crates/m4d-packaging/src/background_flood.rs:108–123`, `crates/m4d-packaging/src/pipeline_seg.rs:49–95`, `crates/m4d-format/src/package.rs:506`
- **Details:**
  - `TiffSource::read_band_f32` decodes the full 2D plane on every Mode B Y-band call (`gy`× redundant decompression across Rayon workers, defeating Mode B's memory cap).
  - `build_mask_for_volume` loads up to 64 full `f32` Z-planes concurrently; `build_coarse_level` buffers every encoded brick of a coarse level in memory (and calls uncached `File::open` per child brick); `write_packaged_segmentation` buffers all non-zero chunks for a 3D timepoint in one `HashMap`.
- **Fix & Perf Guardrails:**
  - `tiff 0.11.3` supports partial strip/tile reads (`chunk_dimensions()`, `chunk_data_dimensions()`, `read_chunk`). Use it for multi-strip/tiled TIFFs (note: `ChunkType::Tile` returns `(tile_w, tile_h)` tiles with `tiles_across = width.div_ceil(tile_w)` chunks per tile-row and smaller edge tiles, not full-width strips; bounds-check `chunk_index` because `chunk_dimensions()`/`chunk_data_dimensions()` unwrap internally), **and** compute `y_band_bricks` dynamically from `ram_budget_bytes` instead of hardcoding `1` (`hierarchy.rs:236`) because single-strip ImageJ/Fiji TIFFs still decode the full plane per `read_chunk(0)`.
  - Stream `build_mask_for_volume` (bounded concurrent Z-planes or plane-by-plane compact bitmask), `build_coarse_level` (Z-slab streaming + cached shard `File` handles in `PackageWriter` + slab-local child-brick cache), and `write_packaged_segmentation` (flush per `bz` slab when `z % 64 == 63 || z + 1 == nz`).

### I-12: Microscopy source metadata, channel-order, MRC `Int8`, and 4 GiB TIFF export bugs
- **Locations:** `crates/m4d-packaging/src/tiff_meta.rs:126–163, 228–245`, `crates/m4d-packaging/src/tiff_source.rs:290–323, 523–538`, `crates/m4d-packaging/src/mrc_source.rs:348–353`, `crates/m4d-annotations/src/export_tiff.rs:41–52`
- **Details:**
  - ImageJ TIFFs with `ResolutionUnit = 1` scale only Z (`[x, y, z * mult]`), leaving XY off by 1000× for `nm`/`mm`; `parse_unit_str`/`unit_to_um_multiplier` omit `Å`/`angstrom`/`cm`/`m`; OME-TIFF applies `PhysicalSizeXUnit` to Y/Z and ignores `TimeIncrementUnit` (`ps`/`ns`/`us`/`ms`/`s`/`min`/`h`); both OME and ImageJ (`tiff_meta.rs:136, 141, 156, 161`) check `> 0.0` without `.is_finite()`.
  - Multi-file multi-page TIFF sequences hardcode `XYCZT` (`zi * c + ch`), ignoring OME `DimensionOrder`.
  - `MrcMode::Int8` (MRC2014 Mode 0, signed `i8`) decodes bytes as unsigned `u8`.
  - `export_labels_tiff_16bit` uses uncompressed Classic 32-bit TIFF (`TiffEncoder::new`), overflowing 32-bit offsets above 4 GiB.
- **Fix Guardrails:**
  - **Double-scaling trap:** `read_tiff_resolution_um` already converts `ResolutionUnit == 2` (inch) and `3` (cm) to `µm`; pass unit provenance so XY is multiplied by `mult` **only** when `ResolutionUnit == 1`.
  - Size-gate `TiffEncoder::new_big()` (e.g. estimated size `> 3.5 GiB`) so smaller stacks remain Classic TIFF compatible with older Fiji/ImageJ plugins.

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

### I-17: Morphology erodes volume borders / erases 2D stacks, violates `A ⊆ Close(A)`, and freezes UI thread
- **Locations:** `crates/m4d-annotations/src/morphology.rs:83–99, 173–181, 321–334, 351–356, 396–419`, `crates/m4d-viewer/src/annotations_edit.rs:444–469, 471`
- **Details:** Promoted P2 → P1 (total data erasure on 2D/thin stacks + multi-minute UI-thread freeze).
  - `run_erode` treats out-of-bounds neighbors as background (`keep = false`), violating `A ⊆ Close(A)` on boundary faces and deleting **100%** of labels on single-slice (`nz == 1`) or thin (`nz <= 2r`) stacks across `Close`, `Open`, and `Erode`.
  - Even away from borders, if `target_label` touches a locked label (or another label with `overwrite_others = false`), `dilate` cannot expand into it and `erode` still erodes `target_label` away from the neighbor.
  - Both `run_morphology` (`annotations_edit.rs:471`) and `run_expand_shrink` (`annotations_edit.rs:444–469`) run **synchronously on the main UI thread** with brute-force `O(V × r³)` scans (up to ~1.1M offsets/voxel at `r = 64`) and no cancellation check.
- **Fix & Perf Guardrails:**
  - Run binary `Close` on the target mask (never erasing original `target_label` voxels in `Close`'s erode phase) and apply `Close(A) \ A` respecting `locked`/`overwrite_others`. For `Erode` and `Open`, use Neumann / OOB-ignored volume boundaries (no background seeds outside `[0, dims)`) so 2D/thin stacks and boundary faces are not shaved or erased.
  - Replace brute-force `O(V × r³)` with a separable 3-pass Felzenszwalb-Huttenlocher exact squared Euclidean Distance Transform (`w_a = 1 / r_a²` using `.max(0.5)`-clamped voxel radii from `morphology.rs:173–181`) decomposed into connected chunk-neighborhood components or tiled blocks with a `ceil(r)` halo — do **not** run a single global tight-bbox EDT (multi-GiB OOM on sparse labels at opposite corners, e.g. 8.6 GiB on `2048×2048×512`). Check `cancel` per Z-slice/chunk and offload large bboxes to a background worker like Connected Fill.

---

## P2 — Medium (VR Receiver, Shaders, Viewer State & Validation)

### I-15: VR Passthrough AR negotiation, WebCodecs HEVC level, WebGL2 leaks & IPv6/TLS bugs
- **Locations:** `crates/m4d-vr/src/lib.rs:292–304`, `crates/m4d-vr/receiver/app.js:18, 83–91, 115–123, 148–165, 236–243`, `crates/m4d-vr/receiver/decode.js:8, 90–156, 188–191, 301–348`, `crates/m4d-vr/src/lan/server.rs:138–149`, `crates/m4d-vr/src/lan/tls.rs:11–29`
- **Details:**
  - Host ignores `caps.supports_ar`; receiver never resets `isArMode` on XR end; `requestModeSwitch` runs inside `ws.onmessage` without transient user activation (ejecting headsets to 2D). Consider toggling opaque-vs-transparent clear color inside a single `immersive-ar` session on AR-capable headsets (avoiding teardown entirely), or showing a non-destructive mode-switch prompt instead of calling `xrSession.end()` blindly.
  - `HEVC_CODEC` hardcodes Level 4.0 (`hvc1.1.6.L120.90`, 1080p@30) for 2K–4K VR stereo (upgrade to Level 5.1/5.2 `L153`/`L156` or probe progressively in `detectCaps()`); decode errors loop on `RequestIdr` without codec fallback; `decodeServerMessage` lacks bounds checks; worker alpha errors leave `awaitingOutput = true` (spurious watchdog reset).
  - `XrGlRenderer::dispose()` is never called on XR session end or disconnect, leaking WebGL2 textures/VAOs.
  - IPv6 URLs omit `[...]` brackets; explicit non-loopback `bind_addr` is overridden by `primary_lan_ip()` (only substitute when unspecified); `tls.rs` omits `::1` SAN and keys cached certs on rotating link-local (`fe80::`) / temporary privacy IPv6 addresses.

### I-16: Shader `NaN`, depth wrap, jitter offset, anisotropic normals, `>12` LOD OOB & hash cap
- **Locations:** `crates/m4d-render/src/shaders/volume_snippets.rs:91–98, 209–226`, `crates/m4d-render/src/shaders/mod.rs:36, 279`, `crates/m4d-render/src/uniforms.rs:200–214`, `crates/m4d-render/src/params.rs:122–128`, `crates/m4d-render/src/tracks_gpu.rs:117–130`, `crates/m4d-render/src/shaders/volume_iso.rs:39–326`, `crates/m4d-render/src/shaders/volume_mip.rs:262`, `crates/m4d-render/src/renderer.rs:387`, `crates/m4d-render/src/render_volume.rs:70`, `crates/m4d-render/src/atlas.rs:449–462, 553–564, 625, 641–654`, `crates/m4d-render/src/picking_volume.rs:155–173`
- **Details & Zero-Overhead Fix Guardrails:**
  - `normalize(ldir - rd)` and zero `light_dir` produce `NaN` in ISO specular (missing `diff > 0.0` and `length(ldir - rd) > 1e-5` guards); sanitize `light_dir` (non-zero unit fallback) and all `ChannelGpu` floats (`opacity`, `window_low`, `window_high`, `iso_low`, `iso_high`, and `gamma` — all pass `NaN` through `.clamp()` or straight into `ChannelGpu` at `params.rs:122–128`) on CPU. *(Note: `pow(0.0, inv_gamma)` itself is well-defined per WGSL §17.5.46 because `inv_gamma` is clamped to `0.05..=20.0`; only CPU `NaN` gamma bypasses `.clamp()`. Keep `map_intensity` branchless.)*
  - Track sphere fragment depth wraps to `1.0` when its front hemisphere protrudes behind the camera (`clip.w <= 0.0`).
  - `JitterMode::PerSample` stores unjittered `t` instead of `sample_t` in single-channel ISO and MIP+label (fix with branchless `clamp(sample_t + f32(i) * dt, t_enter, t_exit)`).
  - `label_surface_shade_wgsl` omits dividing finite-difference gradients by `level_rel_scale[label_lod]` (2×–4× Z-normal skew on anisotropic pyramids); `levels.len() > MAX_LOD_LEVELS (12)` indexes `[_; 12]` uniform arrays out of bounds.
  - GPU page-table lookup aborts at 64 linear probes (50% load) — deduplicate `active` keys first inside `GpuPageTable::rebuild()` (preventing infinite loops on >64 duplicates/collisions), measure `max_probes` on CPU, and double table capacity only up to `max_storage_buffer_binding_size` (falling back to passing `max_probes` via uniform if the cap is hit). `ScalarAtlas` pushes deferred bricks to the MRU end of `lru` instead of restoring the front; minor GPU-vs-CPU picking mismatches (`iso_low > iso_high`, front section planes, 16-channel 3D cap).

### I-18: Tracks undo spin, minimized-window config clobber, silent decode/commit errors & HardSwap flicker
- **Locations:** `crates/m4d-app/src/app_actions.rs:77–116, 312`, `crates/m4d-app/src/app_keyboard.rs:115–145`, `crates/m4d-app/src/app_viewer.rs:264–289`, `crates/m4d-app/src/tracks_ui.rs:268–280`, `crates/m4d-viewer/src/session.rs:559–568`, `crates/m4d-app/src/main.rs:112–123`, `crates/m4d-viewer/src/brick_cache.rs:171–184`, `crates/m4d-viewer/src/residency_gpu.rs:183–189, 230–237`, `crates/m4d-viewer/src/session_render.rs:143–145`, `crates/m4d-viewer/src/stereo_session.rs:225–395`, `crates/m4d-vr/src/controller_frame.rs:90–180`, `crates/m4d-viewer/src/annotations_edit.rs:104–127`, `crates/m4d-app/src/app_shell.rs:81–219`
- **Details & Guardrails:**
  - Tracks Undo/Redo does not reconcile `active_track_id` (leaving a permanent 15 Hz Volume3D pulse spin after undoing creation) and `Ctrl+Z/Y` is not blocked during active track drags (centralize `undo_tracks()`/`redo_tracks()` to reconcile `active_track_id`/`hovered_track_id`/`drag_track_override`).
  - Minimized (`0×0`) resize configures a `1×1` swapchain and overwrites `settings.json` window size to `640×480` (early-return on `width == 0 || height == 0`, skip `render()` while minimized).
  - `failed_bricks`/`last_decode_error` are never displayed in UI and `CachedPayload::Failed` is never cleared on 1-timepoint datasets.
  - **HardSwap black flash (two sites: `residency_gpu.rs:183–189` and `230–237`):** Do **not** remove `renderer.update_page_table(gpu, &[])` — keeping the old page table active while overwriting evicted atlas slots reintroduces P0 GPU brick aliasing/corruption. On desktop, track per-target validity (invalidated on tab/session change, resize, interactive-3D target swap in `app_viewer.rs:264–289`, layout show, and initial open) before skipping panel draws in `session_render.rs:143–145` while `!pub_report.has_published` so stale pixels from another tab, hidden panel, or blank target are never frozen on screen. On VR stereo (which bypasses `session_render.rs`), expose `has_published` on `StereoResidencyReport` (`stereo_session.rs:225–395`) so `controller_frame.rs:90–180` skips `render_and_encode` during HardSwap and holds the last stereo frame.
  - `finish_seg_stroke` SQLite commit errors leave uncommitted voxels in `LabelAtlas` (set `full_sync_needed = true` on error); `resize_atlas_budget` errors (`app_actions.rs:312`) are discarded after persisting `settings.json`; `status_error` is not drawn while the Import Wizard is open.

### I-19: Boundary validation, TIFF/CSV/flood-fill & Linux cgroup telemetry gaps
- **Locations:** `crates/m4d-format/src/manifest.rs:102–105, 139, 247–260, 340`, `crates/m4d-format/src/package.rs:179, 207`, `crates/m4d-format/src/index.rs:245–256`, `crates/m4d-annotations/src/label_io.rs:503–520`, `crates/m4d-packaging/src/tiff_source.rs:469–520`, `crates/m4d-packaging/src/pipeline_types.rs:25`, `crates/m4d-packaging/src/pipeline_seg.rs:60`, `crates/m4d-annotations/src/tracks_csv.rs:28–32, 63–66, 118–121`, `crates/m4d-packaging/src/background_flood.rs:93–100, 148–150, 220`, `crates/m4d-format/src/os.rs:145–156`, `crates/m4d-format/src/telemetry.rs:196–207`
- **Details:**
  - `Manifest::validate()` omits `package_range[0] <= package_range[1]` (panics in `source_to_package`), `dimensions_xyz` overflow (panics in `brick_count`), and `auto_contrast_window` unchecked sum; `PackageReader` allocates up to 1 GiB before checking shard size / max plausible brick size; `IndexReader::open` omits header geometry/shard/kind-3 validation; `SegmentationStore::import_sqlite` doesn't validate `(lod, bx, by, bz)` bounds (allowing `u32` overflow panics).
  - `count_ifds` silently truncates corrupt TIFFs; `f16` TIFFs (`DecodingResult::F16`) fail mid-packaging; `PackagingWarning::NonfiniteReplacements` is never emitted; multi-channel seg TIFF drops channels `>= 1`.
  - Track CSV import rejects UTF-8 BOM headers, fails on self-parenting root tracks (`parent_id == track_id`), and coerces invalid non-empty `z` text to `0.0` (keep empty `""` as `0.0` for 2D CSVs, reject/skip non-empty invalid text or `NaN`/`Inf`).
  - `background_flood` forces `seed_from_border = true` when interior seeds combine with `remove_nonfinite`, uses hardcoded `1e-4` absolute tolerance (breaks on small normalized floats and large `f32` ULPs), and does not dilate interior non-finite voxels.
  - Linux cgroup telemetry clamps `available_bytes` to cgroup limits while keeping host `total_bytes`, reporting `host_total - cgroup_avail` as "used" (return `(cgroup_limit, cgroup_avail)` and clamp `total = host_total.min(cgroup_limit)`).

---

## P3 — Low (Minor Edge Cases & Polish)

### I-20: Minor cross-crate edge cases
- **`m4d-app`:** `format_compact_scientific` loops infinitely for `f64 >= 1.795e308` (`intensity_window.rs:129–163`, trivial 2-line guard); `TrackTool::Edit` commits twice per drag (`viewer_input.rs:255, 498`; `viewer_ui.rs:144`); locked track buttons remain enabled (`tracks_ui.rs:193–213`); 2D `ExpandShrink` on empty background still mutates the active label (`viewer_input.rs:451–459`); `default_filtering`/`show_crosshairs` aren't saved back to `config`; releasing Focus drag over floating chrome leaves egui drag temp state until next frame off chrome; `seg_ui.rs:397` hardcodes `"µm"`; `vr_ui.rs:307` displays 0-based timepoints.
- **`m4d-annotations` / `m4d-packaging` / `m4d-format` / `m4d-vr`:** Store-layer `locked` guard omitted in `delete_label`, `clear_label_at_t`, `delete_track`, and `TracksStore::undo`/`redo`; `append_shard_bytes` leaves dirty buffer on partial error (`package.rs:439–450`); huge `dilation_radius` loops without clamping to grid bounds; `extract_xml_attr` ignores single-quoted XML attributes; `existing_ancestor` probes `/` for relative nonexistent paths (`os.rs:394–402`); `apply_brush_stroke` passes unchanged chunks to `apply_l0_edits`; `zstd-worker.js` caches a trapped WASM instance after `panic = "abort"` and omits `expectedLen <= i32::MAX`.

---

## Cross-Issue Dependencies

- `I-02 → I-01`: Fix Windows `transmute` Clippy errors before enabling Windows in the CI matrix.
- `I-07 ↔ I-08`: Both touch packaged-segmentation loading in `crates/m4d-viewer/src/annotations.rs:289–294`.
- `I-09 ↔ I-18`: Both touch `app_shell.rs`, `session_render.rs`, and `track_pulse_wait`.
- `I-10 ↔ I-09 & I-18`: HiDPI `Volume3D` scaling raises raymarch cost and brick pressure, interacting directly with `Mailbox` pacing and HardSwap thresholds.
- `I-13 ↔ I-14`: Both refactor `crates/m4d-vr/src/lan/server.rs` channel topology (latest-wins `SceneOverlay` outbound + coalesced `PoseInput` / lossless control inbound).
- `I-15 ↔ I-13`: `caps.supports_ar` and Passthrough UX interact with `vr_ui.rs` and the VR menu layout.
