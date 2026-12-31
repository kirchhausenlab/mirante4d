# Architecture

## Crate Tower

Mirante4D is an eight-crate Rust workspace (plus dev-only `m4d-testkit`) with strict one-way dependencies:

```text
m4d-app
 ├── m4d-vr
 │    ├── m4d-viewer
 │    ├── m4d-render ── m4d-format
 │    ├── m4d-video-enc
 │    ├── m4d-annotations ── m4d-format
 │    └── m4d-format
 ├── m4d-viewer
 │    ├── m4d-render ── m4d-format
 │    ├── m4d-annotations ── m4d-format
 │    └── m4d-format
 ├── m4d-render
 ├── m4d-video-enc
 ├── m4d-packaging ── m4d-format, m4d-annotations
 ├── m4d-annotations
 └── m4d-format
```

| Crate | Responsibility |
| --- | --- |
| `m4d-format` | `.m4d` v1 reader/writer, seekable `index.bin` (3-state brick flags), `histograms.bin`, Zstd + SIMD CRC32C brick codec, `f64` geometry, OS primitives (positioned I/O, locks, atomic writes, memory/scratch queries), locked `TempPackageGuard` / startup sweep / atomic package relocation, and condvar-parked 1 Hz `TelemetryMonitor`. |
| `m4d-packaging` | TIFF, OME-TIFF, ImageJ, and MRC inspection; `t=0` border-padding auto-detection, coverslip glass-angle auto-detection (`glass_detect`), 3D flood fill + separable dilation; parallel calibration; Mode A/B masked pyramid + push-pull halo fill; packaged label SQLite output. |
| `m4d-annotations` | Isolated SQLite stores for Segmentation, Tracks, and ROIs (`RoiShape` oriented `center`/`half_extents`/`rotation` quaternion) in PID/UUID-locked session dirs with 3-way crash recovery, shared `UndoClock` global MRU Undo/Redo, anisotropy-aligned label LODs, Connected Fill, Morphology, 16-bit TIFF export, TrackMate/Napari CSV I/O, Fiji `.roi`/`.zip` interop (incl. polygon round-trip for rotated XY boxes/ellipsoids and per-Z rotated 3D slicing), quantitative ROI/label measurement (fast axis-aligned, rotated discrete, and tiled oblique trilinear), and line profile sampling. |
| `m4d-video-enc` | Low-latency BT.709 Full-Range video encoders (`NVENC` on Linux/Windows, `VideoToolbox` on macOS, `VA-API` H.264 on Linux, sync/SW-only `MediaFoundation` on Windows) with multi-threaded Zstd lossless fallback (`unsafe_code = "deny"` for localized FFI). |
| `m4d-render` | Headless `wgpu` engine: paged 3D scalar/label atlases + `MaskPool`, `DirectBrickDir` + SSBO hash page tables, arbitrary-plane 2D slices (unlimited channels), 2-pass 3D composition (opaque geometry + 7 specialized `8×8`-tile compute raymarch pipelines with visible-channel 3D packing up to 16 simultaneous channels, foveation, half-space clip plane, premultiplied alpha), NV12/R8-alpha packing, `GpuPassTimer`, and CPU/GPU picking. |
| `m4d-viewer` | Headless viewer core: `ViewerState`, Stage/Glass reference frames (`ReferenceMode`, session `GlassReference` overrides), unified `ActiveTool`/`tool_epoch`, `ViewerCommand` reducer (incl. `AlignSlicesToFrame`), GPU-aware `MemoryBudgets`, 2D-first / leftover-3D LOD planning (`compile.rs`, `compile_lod.rs`), Focus View ROI planning, async `BrickCache`, atomic whole-LOD `ResidencyManager`, `RoiJobPool`/`LiveProfileWorker`, `park`/`resume` tab lifecycle, and horizon-gated `PlaybackController`. |
| `m4d-vr` | Pure-Rust LAN WebXR host (`unsafe_code = "forbid"`): single-port HTTPS + `wss://` server with persisted LAN TLS certs, QR/PIN pairing, 2-frame credit flow control, embedded JS receiver + `zstd.wasm`, `DatasetRig`, `VrSliceRig`, offscreen `egui` wrist menu, `VrInputRouter`, `VrAuthoringState` (incl. 6-DoF ROI authoring, VR slice-plane snap, and 3-axis rotation rings), and `StereoPipeline`. |
| `m4d-app` | Cross-platform desktop shell (`winit` + `egui` + `rfd`): Start/Open/Import screens (Temporary-by-default setup wizard with optional name, unlimited channel rows, and live/dormant promotion via `Save dataset as...`), multi-dataset tabs (single active runtime; dormant tabs parked and GPU-unloaded; unified unsaved-work close/quit modal incl. ROIs), two-row top menu beside the full-height right inspector sidebar (`Channel/Render/Settings` aligned with Row 1), universal desktop widget tooltips enforced at compile time via `crates/m4d-app/clippy.toml` (`disallowed-methods`) and `tooltips.rs`, floating ROI Manager (`Center`/`Size`/`Rot`/`Align slice`) / Results / Plot Profile windows, `Ctrl`-gated 2D/3D ROI rotation gizmos & handle editing (`Ctrl+Right`), bare `Right` authoring/Focus View ROI tools, unified 2D/3D navigation, Resource Monitor, shared `UiSurface { Desktop, Vr }` panels, and `m4d-bench` (`unsafe_code = "deny"`, localized solely to `macos_open.rs` for AppKit `application:openURLs:`). |
| `m4d-testkit` | Dev-only (`publish = false`) fixture and golden comparison helpers depending only on `m4d-format`. |

## Concurrency Model

No async runtime (`tokio`) is used anywhere in the workspace:

- **Main thread:** Exclusively owns UI state, `ViewerState`, `wgpu::Device`/`Queue`, `VolumeRenderer`, and `VrController` (woken via `winit::EventLoopProxy` on LAN VR events or completed dialogs).
- **Brick decode pool:** `available_parallelism().clamp(1, 8)` OS threads (logical CPU concurrency, fallback `4`; `crossbeam-channel`) with a bounded FIFO shard FD cache (cap 64) and generation-based cancellation; main thread uploads within a 2–12 ms frame budget.
- **Packaging, fill & ROI workers:** Dedicated background threads for packaging, segmentation fill/morphology, and `RoiJobPool` / coalescing `LiveProfileWorker` communicating via typed channels and `AtomicBool` cancel flags (Rayon pools inside packaging).
- **Telemetry thread:** Single condvar-parked thread in `m4d-format` polling at 1 Hz only while a resource view is open.
- **LAN VR threads:** Dedicated accept thread + per-connection WebSocket/HTTP threads (capped at 16) bridged to the main thread via channels and `EventLoopProxy`.

## VR Architecture Guardrails

1. `m4d-render` stays headless and view-agnostic: renders arbitrary `&CameraView`s (`Perspective`, `Orthographic`, `Frustum`) and arbitrary 3D slice planes into offscreen `wgpu::Texture`s.
2. `m4d-viewer` stays headless with zero `winit`/`egui`/OS coupling so desktop and VR share one `ViewerSession` and `ViewerCommand` set.
3. `m4d-vr` never depends on `m4d-app`; `m4d-app` injects shared `UiSurface::Vr` panels into `VrController::tick_with_ui`.
4. Render targets and 3D brick atlases share one parameterized VRAM budget supporting in-place resize without dataset reload.

See also: [`.m4d` v1 Format](format.md) · [State Machines](state-machines.md) · [VR & AR](vr.md) · [Testing](testing.md) · [Open Issues](issues.md).
