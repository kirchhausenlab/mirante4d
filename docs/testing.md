# Testing & Benchmarking

Every test executes real production code without mocking first-party crates (substituting only external OS file dialogs via `DialogProvider`) and validates outputs against independent analytical oracles, live cross-boundary decoders, or frozen golden fixtures.

## Running Tests

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

On hosts with both NVIDIA Vulkan and Mesa Lavapipe installed, run headless GPU tests against both drivers:

```sh
cargo test -p m4d-render --test render_boundary
VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json cargo test -p m4d-render --test render_boundary
```

To intentionally regenerate golden fixtures after an approved visual or schema change:

```sh
M4D_UPDATE_GOLDENS=1 cargo test -p m4d-format -p m4d-render -p m4d-vr
```

When a rendered PNG golden fails, `<name>.actual.png` and an amplified `<name>.diff.png` are written to `target/golden-diffs/`.

## Three Test Tiers

1. **Full End-to-End Suites (`m4d-app`)** — zero mocks, real `wgpu` + `egui_wgpu` compositing, real SQLite, real TLS/`wss://`:
   - `e2e_desktop`: Full desktop app workflows — Start screen 6-row auto-shrinking recent datasets list + non-clipping popup Memory settings, dedicated Open Dataset & Setup per-channel drag-and-drop `PathSelection` boxes (single-drop validation, hit-testing, fallback, clear), TIFF setup/preflight/packaging/reopen after source deletion, opening rejections & dirty close discard, multi-dataset tab switching / duplicate-open `"Switch to tab"` notice / undo-clear & preprocessing-cancel guards / dormant dirty-tab close confirmation, Focus View ROI editing / 3D centroid placement / L0 refinement / 2D cyan overlay / camera-preserving exit, on-demand Resource Monitor popover & Settings telemetry gating, all 9 layouts + layout-filtered 3D sections + resize + orthographic switch, linked 2D/3D navigation + 6 axis snaps + `0.75×` interactive 3D GPU downscale/restore, 2D/3D hover readouts & aids, Auto contrast / Invert / Viridis LUT / dual-range slider / float domains / source-unit brightness-contrast round-trip / theme & overlays, PNG screenshot export, full segmentation painting / Undo / Redo / Escape cancel / 3D disk brush / clipping / Connected Fill / PickLabel / TIFF export / crash-recovery modal, tracks Place/Edit/Erase/3D hover + `AnnotationBridge` CSV & seg-to-tracks conversion, forward/reverse/wrap playback, keyboard scrubbing, 2D L0 zoom refinement, and live RAM/VRAM budget resize.
   - `e2e_vr`: Full desktop-to-VR lifecycle — clicking `"Enter VR"` in `AppUi`, verifying desktop QR/PIN/controls, real TLS HTTPS asset serving (`/`, `/zstd.wasm`, `/controllers.bin`), `wss://` pairing & stereo streaming + bounded live eye-size resize, interactive right-hand laser aim hitting the real `draw_vr_in_headset_menu` (`SceneOverlay` + non-blank `MenuTexture` & `StereoFrame`), and returning to desktop with dataset/annotations intact.
2. **Boundary Integration Suites** — targeting data/API boundaries where schemas or contracts can drift:
   - `m4d-format/tests/format_boundary.rs`: `.m4d` v1 `U16`/`U8` round-trips, 3-state `AllVoid`/`AllValid`/`Boundary` brick round-trip & corruption checks, constant brick omission, multi-shard rollover, CRC32C rejection across `shards/*.bin`, `index.bin`, and `histograms.bin`, anisotropy-aware LOD pyramid, exclusive session lock contention, positioned I/O (`read_exact_at`/`write_all_at`), atomic publish, OS memory/scratch queries, on-demand `TelemetryMonitor` sampling, and sub-range non-constant brick counting.
   - `m4d-packaging/tests/packaging_boundary.rs`: OME-TIFF Mode A ≡ Mode B bit-exactness, `U8` target packaging, ImageJ hyperstacks, multi-file TIFF directory sequences, float32 `NaN`/`±Inf` sanitization, MRC f32 4D, multi-channel separate sources + packaged segmentation + `t=0` border-padding auto-detection (including multi-value padding & reuse across `T`) / 3D flood fill / separable dilation / masked histograms / push-pull halo fill, and cancellation cleanup.
   - `m4d-annotations/tests/annotations_boundary/`: Real SQLite Segmentation & Tracks stores, foreground-preserving anisotropy-aligned label LODs, brick-crossing ISO Connected Fill + forward DDA + `SliceXz`/`SliceYz`/`RawRange`, all 4 Morphology ops (`Dilate`/`Erode`/`Open`/`Close`), label locks/reorder/copy/read-only import, Undo/Redo, crash recovery, multi-timepoint `Stack3D`/`Slices2D` TIFF export, and CSV import/export.
   - `m4d-render/tests/render_boundary/`: All 7 specialized volume compute shader variants (`AllMip×{One,Multi}`, `AllIso×{One,Multi}`, `AllDvr×{One,Multi}` Beer-Lambert oracle, `General` matte non-occluded ISO+MIP+DVR), `background_mask.rs` (normal & inverted 2D/3D rendering of `AllVoid`/`Boundary` bricks, ISO boundary-to-AllValid face continuity, coarse fallback, multi-channel slices, and `MaskPool` dynamic growth/reclamation), `GpuPassTimer` hardware timestamp queries, `AtlasLayout` capacity / `ScalarAtlas` upload / high-coordinate `GpuPageTable` lookup, brick-boundary trilinear halo continuity (`x=63..64`), 50K coordinate precision & coarse-LOD fallback, categorical labels/tracks/3D slice depth occlusion, asymmetric `Projection::Frustum` stereo parallax, detached world-space lighting, hybrid-safe foveation alignment, BT.709 Full-Range `RgbaToNv12Pass` seam isolation, premultiplied Passthrough alpha + `R8AlphaPackPass`, analytical half-space `clip_plane` cut-face normals matching CPU ray picking, and non-zero-origin `DirectBrickDir` sub-volume rendering + cyan Focus ROI wireframe.
   - `m4d-viewer/tests/viewer_boundary/`: Idle-panel skip, 2D-only playback omitting volume bricks, `lod_and_sections.rs` (layout-filtered 3D sections planning/rendering/picking including multi-brick layout switches, zero 3D allocations when 3D is hidden, 2D-first + leftover-3D VRAM budgeting without deadlocks, tight-VRAM same-`t` slice scroll, oblique tilt, and 3D-only label LODs), atomic whole-LOD presentation across refinement & `Preparing`/`Delayed`/`Advancing` playback, 3D resident-tail zero-reload, sparse-label zero-bleed into empty chunks, multi-LOD segmentation GPU sync & hidden-intensity 3D label picking, exact 45° oblique slab culling, dual-eye `step_stereo_residency` LOD convergence over real non-constant bricks, Focus View L0 refinement under tight VRAM + camera-preserving exit, `ViewerSession::park`/`resume` state & unsaved-annotation preservation, and capped `Auto` VRAM budget bounds.
   - `m4d-video-enc/tests/encoder_boundary.rs`: Zstd `RGBA8`/`R8`/`NV12` round-trips, `EncoderConfig` validation, and single-pass hardware encoder bitstream/Annex-B verification or clean unsupported error handling.
   - `m4d-vr/tests/`: `protocol_boundary.rs` (bidirectional Rust `protocol.rs` ↔ Node.js `receiver/decode.js` wire compatibility across every client/server tag and field, plus `CreditPipeline` 2-frame cap and watchdog IDR recovery) and `rig_and_authoring.rs` (`DatasetRig` 6-DoF grab/twist/guard/cancel/reset, offscreen `egui` laser + virtual keyboard, `VrSliceRig` gestures & anti-flicker offset, and `VrAuthoringState` 3D brush/fill/tracks/shortcuts with shown-frame admission gating).
3. **Golden Regressions** — compact committed fixtures grounded in real schemas and deterministic rendering:
   - `crates/m4d-format/tests/goldens/v1_minimal.m4d/`: Deterministic `.m4d` v1 binary container golden (`manifest.json`, `index.bin`, `histograms.bin`, `shards/s000000.bin`).
   - `crates/m4d-vr/tests/goldens/wire_v1.json`: Canonical binary wire vectors for tags `0x01..0x05` and `0x81..0x85`.
   - `crates/m4d-annotations/tests/goldens/{trackmate,napari}.csv`: Grounded TrackMate and Napari CSV schemas.
   - `crates/m4d-render/tests/goldens/*.png`: Seven `128×128` deterministic RGBA8 goldens (`slice_2d_multichannel_labels`, `vol_3d_all_mip`, `vol_3d_all_iso_clip_plane`, `vol_3d_all_dvr`, `vol_3d_general_mixed_annotations`, `vr_stereo_foveated_left`, `vr_passthrough_alpha`), checked with `max_abs_diff <= 2` and `rmse <= 1.0`.

Shared fixture builders and golden comparison helpers live in the private dev-only crate `m4d-testkit` (`publish = false`, `[dev-dependencies]` only).

## Release Performance Profiling (`m4d-bench`)

Never assert performance inside debug functional tests. Measure performance in `--release` via `m4d-bench`, which uses hardware `wgpu::Features::TIMESTAMP_QUERY` GPU pass timers (when supported by the adapter), warmup discard, `p50`/`p95`/`p99` percentiles, VRAM/RSS telemetry, JSON export, and baseline regression comparison:

```sh
cargo run --release --bin m4d-bench
cargo run --release --bin m4d-bench -- --filter vol_3d --json /tmp/baseline.json
cargo run --release --bin m4d-bench -- --filter vol_3d --compare /tmp/baseline.json --threshold 10
cargo run --release --bin m4d-bench -- /path/to/dataset.m4d --stereo --foveation strong --eye-size 1024
```
