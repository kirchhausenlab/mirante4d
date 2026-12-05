# Architecture

## Crate Tower

Mirante4D is an eight-crate Rust workspace with strict one-way dependencies:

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
 └── m4d-annotations
```

- `m4d-format`: `.m4d` v1 sharded binary package reader/writer, seekable `index.bin` with 3-state brick flags (`AllValid`/`AllVoid`/`Boundary`), valid-voxel `histograms.bin`, Zstd + optional packed 1-bit validity mask + SIMD CRC32C bricks, `f64` physical/voxel geometry, intensity mappings, portable OS primitives (positioned I/O, atomic publish, memory/cgroup queries, `tmpfs`-aware scratch resolution), and an on-demand 1 Hz system/app resource `TelemetryMonitor` (CPU, RAM, GPU VRAM/utilization via `sysinfo`).
- `m4d-packaging`: Source dataset inspection (TIFF, OME-TIFF, ImageJ hyperstacks, MRC) with automatic voxel spacing extraction, fast `t=0` per-channel border-padding auto-detection (reused across all `T`), 3D 6-connected flood fill + `O(N)` separable dilation, parallel masked calibration, Mode A/B strip-banded masked hierarchy construction with 2-pass push-pull halo fill for `Boundary` bricks, and `.m4d` v1 output.
- `m4d-annotations`: Isolated SQLite stores for Segmentation and Tracks inside PID/UUID-locked local session directories with startup crash recovery, multi-step Undo/Redo, foreground-preserving anisotropy-aligned label LODs, direct-read Connected Fill, cached Morphology, buffered TIFF export, and TrackMate/Napari CSV import/export.
- `m4d-video-enc`: Platform-native low-latency hardware video encoders (CUDA/NVENC on Linux/Windows, VA-API on Linux, VideoToolbox on macOS, MediaFoundation on Windows) emitting BT.709 Full-Range IPPP H.264/HEVC bitstreams with automatic multi-threaded Zstd lossless (`RGBA8`/`R8`/`NV12`) fallback. The only workspace crate with localized FFI `unsafe` (`unsafe_code = "deny"`).
- `m4d-render`: Headless `wgpu` rendering engine (zero UI/window coupling). Owns budget-scaled paged 3D scalar/categorical atlases and a growable `MaskPool` for `Boundary` brick 1-bit validity masks, O(1) direct 3D brick/label directories (with sub-volume origin offset for ROI-only residency) backed by unified `O(atlas_capacity)` SSBO hash page tables, multi-slot cached `BindGroup`s and growable dynamic geometry buffers, arbitrary-plane single-pass multi-channel 2D slice rendering, physically exact 2-pass 3D composition (Pass 1 opaque layout-filtered slices/tracks/axes/wireframes/focus box; Pass 2 `8×8`-tile compute raymarching with specialized 1-channel/multi-channel mode-family pipelines (`All-MIP`, `All-ISO`, `All-DVR`, `General` — all supporting zero-cost `AllVoid` brick skipping, invert-safe `Boundary` mask checks, segmentation, analytical half-space `clip_plane` cut-face normals, hybrid-safe fixed foveation, and premultiplied passthrough alpha), camera-relative `f64->f32` coordinates, brick-by-brick outer traversal with linear-UVW inner loops and deferred hit shading, and DVR early-ray termination), `u32`-packed BT.709 Full-Range `RgbaToNv12Pass` and `R8AlphaPackPass`, opt-in hardware `GpuPassTimer` timestamp profiling, hover aids, and non-blocking invert/mask-aware CPU/GPU picking.
- `m4d-viewer`: Headless Viewer core (zero UI/window coupling). Owns `ViewerState`, `ViewerCommand` reducer, capped GPU-aware `MemoryBudgets::auto_detect_for_gpu` (`[256 MiB, 8 GiB]` auto VRAM), deterministic 2D-first / zero-3D-when-hidden / leftover-3D LOD and per-frame brick plan compilation (`compile.rs`, `compile_lod.rs` — shared anisotropy-aware `ideal_2d_lod`, layout-filtered 3D section planes, optional 2D/3D label LODs, ROI-only Focus View planning, unified dual-eye `step_stereo_residency`, and exact plane-brick slab culling), async RAM brick cache (`brick_cache.rs`) + atomic whole-LOD GPU residency publisher (`residency.rs`) with leftover-budget 3D resident tail pinning, `ViewerSession::park`/`resume` for full resource unloading across dataset tabs, and horizon-gated 2D/3D-aware Playback (`Stopped`/`Preparing`/`Advancing`/`Delayed`).
- `m4d-vr`: Pure-Rust LAN WebXR host & VR interaction crate (`unsafe_code = "forbid"`, zero dependency on `m4d-app`). Owns `VrBackend` / `LanVrBackend` (same-port HTTPS + `wss://` server with persisted `rcgen` LAN SAN-IP TLS certs, QR + 6-digit PIN pairing, 2-frame receiver-ACK credit flow control), embedded WebXR ES-module receiver + Rust-compiled `zstd.wasm` + `controllers.bin`, `DatasetRig` 6-DoF room placement, `VrSliceRig` 6-DoF slice & clip plane, offscreen `1024×1280` `egui` menu + virtual keyboard, `VrInputRouter`, `VrAuthoringState`, and `StereoPipeline`.
- `m4d-app`: Cross-platform desktop shell (`winit` + `egui` + `rfd`) consuming `&ViewerState` and emitting `Vec<ViewerCommand>`. Manages Start / Open Dataset / Setup drag-and-drop `PathSelection` boxes (`drop_zone.rs`) with an auto-shrinking 6-row recent-datasets list and popup Memory settings, multi-dataset tabs with a single active `ViewerSession`/`VolumeRenderer` runtime (parking dormant tabs and unloading GPU/RAM/SQLite resources with `gpu.wait_idle()`, duplicate-open detection, and confirmation guards for preprocessing, Connected Fill, undo/redo clearing, and unsaved changes), Focus View interactive 2D/3D/sidebar ROI editing, on-demand Resource Monitor popover & Settings meters, offscreen `wgpu::Texture` panels displayed as `egui::TextureId`s, `VrController` with shared `UiSurface { Desktop, Vr }` panels injected into the offscreen VR menu (pausing desktop viewport rendering while VR is active), and the release `m4d-bench` profiler binary.
- `m4d-testkit` (dev-only, `publish = false`): Private shared fixture and golden helper crate depending only on `m4d-format`, used exclusively via `[dev-dependencies]` by integration and E2E tests.

## Concurrency Model

No async runtime (`tokio`) exists in the workspace:

- **Main thread**: Exclusively owns UI state, `ViewerState`, `wgpu::Device`/`Queue`, `VolumeRenderer`, `AtlasCache`, and `VrController` (woken on demand via `winit::EventLoopProxy` when LAN VR poses or ACKs arrive).
- **Brick I/O & decode pool**: Fixed `min(physical_cores, 8)` OS threads (`crossbeam-channel`) with persistent LRU shard FDs and generation-based cancellation; main thread uploads decoded bricks within a 2–4 ms per-frame time budget.
- **Packaging & annotation workers**: Dedicated background threads inside the same process communicating over typed channels and `AtomicBool` cancel flags.
- **Telemetry sampler thread**: Single condvar-parked OS thread in `m4d-format` that sleeps indefinitely when no resource UI is open and polls system/process CPU, RAM, and GPU stats at 1 Hz only while active.
- **LAN VR transport threads**: Dedicated session thread per active WebSocket connection (`TCP_NODELAY = true`) plus short-lived HTTP asset worker threads bridged to the main thread via bounded channels and `EventLoopProxy`.

## VR Architecture Guardrails

1. `m4d-render` stays headless and view-agnostic: renders arbitrary `&CameraView`s (`Projection::Perspective`, `Projection::Orthographic`, `Projection::Frustum`) and arbitrary 3D slice planes `(origin, u, v)` into offscreen `wgpu::Texture`s.
2. `m4d-viewer` stays headless with zero `winit`/`egui`/OS dependencies so desktop UI and VR controllers emit the exact same `ViewerCommand`s and share one `ViewerSession`.
3. `m4d-vr` never depends on `m4d-app`; `m4d-app` injects its shared `UiSurface::Vr` panels into `VrController::tick_with_ui` via closure.
4. GPU render targets and 3D brick atlases share one parameterized VRAM budget supporting in-place resize without reloading datasets.
