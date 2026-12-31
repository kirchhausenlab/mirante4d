# Testing & Benchmarking

Every test executes real production code without mocking first-party crates (substituting only external OS surfaces such as file dialogs via `DialogProvider` and isolated config temp paths) and validates against independent analytical oracles, cross-boundary decoders, or committed golden fixtures.

## Commands

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

On hosts with both hardware Vulkan and Mesa Lavapipe, verify GPU tests on both:

```sh
cargo test -p m4d-render --test render_boundary
VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json cargo test -p m4d-render --test render_boundary
```

Regenerate golden fixtures after an approved visual or schema change (failed PNG goldens write `<name>.actual.png` and `<name>.diff.png` to `target/golden-diffs/`):

```sh
M4D_UPDATE_GOLDENS=1 cargo test -p m4d-format -p m4d-render -p m4d-vr
```

## Test Suites

Shared fixtures and golden helpers live in `m4d-testkit` (`publish = false`, `[dev-dependencies]` only).

| Tier | Crate / Test Target | Coverage |
| --- | --- | --- |
| **E2E** | `m4d-app` — `e2e_desktop/` (15 modules) | Real `AppUi` + `egui_wgpu` + `ViewerSession` + `VolumeRenderer` + SQLite: Start/Open/Import drag-and-drop & packaging, temporary dataset setup/promotion/deletion & unified unsaved-work close/quit modals (incl. ROIs), config isolation & recent removal, multi-tab lifecycle/rollback/confirmations, two-row top menu & right sidebar alignment/scrollbar/resize-restore, Render/Settings/Seg/Tracks sidebars & remove-channel confirmation, universal widget tooltips & AccessKit descriptions (plus compile-time `crates/m4d-app/clippy.toml` guardrail), Focus View ROI (`Right` draw / `Ctrl+Right` handles), ROI drawing/editing/Manager (`Center`/`Size`/`Rot`/`Align slice`/`0°` reset)/Results/Plot Profile/Fiji `.roi`/`.zip`/CSV/global MRU undo/`M` tie-breaker/`MeasureConfig` persistence, Resource Monitor, all 9 layouts, 2D/3D navigation & picking, appearance/LUT/theme/screenshots, segmentation painting/fill/undo/recovery, tracks & playback, modal isolation, input/UI hardening, Milestone 6 & Milestone 8 regressions. |
| **E2E** | `m4d-app` — `e2e_vr/` (`session`, `lan_hardening`, `rois`) | Real desktop `"Enter VR"`, `AppConfig::vr_prefs` persistence & Bitrate/motion-scale/Controls verification, TLS HTTPS asset serving (`/`, `/zstd.wasm`, `/controllers.bin`), `wss://` pairing & takeover, stereo + wrist-menu streaming, `VrMenuTab` surface gating (`Focus View` exit, no desktop-only controls), keyboard clearance, concurrent desktop `draw_ui` + VR async measure menu refresh, return to desktop. |
| **Boundary** | `m4d-format` — `format_boundary`, `format_hardening` | `.m4d` v1 `U8`/`U16` & 3-state brick round-trips, multi-shard rollover, CRC32C rejection, lazy/eager index validation, dirty-buffer writer poison guard, atomic publish rollback, OS locks/I/O/relative scratch paths, `TempPackageGuard` / startup sweep / name validation / atomic relocation, `TelemetryMonitor`. |
| **Boundary** | `m4d-packaging` — `packaging_boundary`, `packaging_hardening` | TIFF / OME-TIFF / ImageJ / multi-file / MRC packaging, Mode A ≡ Mode B bit-exactness, `t=0` padding detection & flood/dilation/halo fill, packaged labels, cancellation & validation. |
| **Boundary** | `m4d-annotations` — `annotations_boundary/` (8 modules) | SQLite Segmentation, Tracks & ROI stores (incl. oriented `qx..qw` round-trip), shared `UndoClock` global MRU undo/redo, Fiji `.roi`/`.zip` & polygon interop (rotated XY box/ellipse), quantitative measure/profile/label stats (incl. oblique flat-2D, rotated discrete, and overhanging box oracles), label LODs, LRU cache, undo/redo purging & atomicity, locked label/track/ROI guards, Connected Fill, Morphology, TIFF/CSV I/O, 3-way crash recovery & orphan session cleanup, NaN/overflow validation. |
| **Boundary** | `m4d-render` — `render_boundary/` (10 modules) | All 7 specialized volume pipelines, visible-channel 3D packing (>16 channels in 2D and visible 16-slot 3D/picking), background masking & `MaskPool`, atlas/page-table/precision/halo continuity, stereo/foveation/NV12, passthrough alpha & clip-plane picking, `DirectBrickDir` sub-volume & Focus box, atlas/cache/profiler lifecycle, 7 deterministic PNG goldens. |
| **Boundary** | `m4d-viewer` — `viewer_boundary/` (9 modules) | 2D-first / leftover-3D LOD & sections planning, atomic whole-LOD residency & tight-VRAM playback, `BrickCache` error handling & RAM shrink, segmentation GPU sync & picking, ROI geometry/slicing/oblique plane draw/`Align slice`/overhang Focus clamp/`RoiJobPool`/`LiveProfileWorker`, Focus View & `park`/`resume`. |
| **Boundary** | `m4d-video-enc` — `encoder_boundary` | Zstd lossless round-trips, `EncoderConfig` validation, Annex-B IDR detection, and hardware encoder GOP/reconfigure or clean unsupported error handling. |
| **Boundary** | `m4d-vr` — `protocol_boundary/` (3 modules), `rig_and_authoring`, `roi_authoring`, `controller_hardening/` (3 modules), `interaction_hardening` | Bidirectional Rust ↔ Node.js receiver protocol & decoder/worker state machines, `CreditPipeline`, `DatasetRig`, `VrSliceRig`, `VrAuthoringState` (incl. 6-DoF ROI authoring, slice-plane snap, rotation rings & singleton gating), `VrMenuSurface`, TLS cert renewal, controller `Fault`/`Suspended`/takeover hardening. |

## Golden Fixtures

- `crates/m4d-format/tests/goldens/v1_minimal.m4d/`: Canonical `.m4d` v1 container (`manifest.json`, `index.bin`, `histograms.bin`, `shards/s000000.bin`).
- `crates/m4d-vr/tests/goldens/wire_v1.json`: Binary wire vectors for tags `0x01..0x05` and `0x81..0x85`.
- `crates/m4d-annotations/tests/goldens/{trackmate,napari}.csv`: TrackMate and Napari CSV import schemas.
- `crates/m4d-render/tests/goldens/*.png`: Seven `128×128` RGBA8 renders (2D slice: `max_abs_diff <= 2`, 0 outliers, `rmse <= 1.0`; 3D volumes: `max_abs_diff <= 8`, 0 outliers, `rmse <= 1.0`; VR foveated/passthrough silhouette goldens: `max_abs_diff <= 8` with `<= 8` silhouette outlier pixels, `rmse <= 1.0` / `2.0` across hardware and Lavapipe drivers).

## Release Profiling (`m4d-bench`)

Never assert wall-clock performance in debug tests. Measure performance in `--release` with `m4d-bench` (hardware `TIMESTAMP_QUERY` GPU timers when supported, warmup discard, `p50`/`p95`/`p99`, process RSS telemetry on Linux, JSON export & baseline diffing):

```sh
cargo run --release --bin m4d-bench
cargo run --release --bin m4d-bench -- --filter vol_3d --json /tmp/baseline.json
cargo run --release --bin m4d-bench -- --filter vol_3d --compare /tmp/baseline.json --threshold 10
cargo run --release --bin m4d-bench -- /path/to/dataset.m4d --stereo --foveation strong --eye-size 1024
```
