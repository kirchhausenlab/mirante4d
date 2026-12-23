## Project description

- Mirante4D is a cross-platform native desktop research application (Linux, macOS, Windows) for inspecting, packaging, rendering, annotating, and playing back large 4D microscopy datasets.
- The central product path is one coherent workflow: inspect source data (TIFF, OME-TIFF, MRC), package it into an immutable `.m4d` v1 sharded container, open that package, and explore/annotate it through synchronized 2D orthogonal slices, 3D volume rendering, sequential playback, segmentation, and tracks.
- Pure Rust architecture: `winit` + `wgpu` (Vulkan / Metal / DX12 with GL fallback) + `egui` + `rfd`, structured as eight focused Cargo crates (`m4d-format`, `m4d-packaging`, `m4d-annotations`, `m4d-video-enc`, `m4d-render`, `m4d-viewer`, `m4d-vr`, `m4d-app`, plus dev-only `m4d-testkit`).

## Guidelines

- Do not, under any circumstances, lie, claim you did something you did not, claim tests passed when they did not, or conceal problems.
- Comments in first-party code (`.rs`, `.wgsl`) are completely banned. Write clearer code instead.
- Do not preserve backward compatibility. Remove obsolete paths instead of adding compatibility layers, fallbacks, or migrations.
- Choose the simplest implementation that fully meets the current requirements. Avoid speculative abstractions, configuration, and indirection.
- Keep modules focused and cohesive (~200–500 LOC target; split cleanly before any file approaches ~700–800 LOC). Never build god-files.
- Follow the one-way crate dependency graph in `docs/architecture.md`. Keep internal seams private.
- Prefer established, well-maintained crates when they reduce overall complexity or improve reliability.
- Make architectural decisions for the long term. Do not accept a stopgap meant to be replaced later.
- UI descriptions: Do not add subtitles, helper text, or descriptive copy beneath headings, labels, cards, or settings by default. Prefer one concise, self-explanatory label.
- Avoid unnecessary defensive code. Validate at I/O/load boundaries, assert internal invariants, no recovery hacks in hot paths.
- Never change production behavior to accommodate testing needs.
- Preserve VR-readiness guardrails: `m4d-render` stays headless and view-agnostic (arbitrary `CameraView`s and arbitrary 3D slice planes into offscreen `wgpu::Texture`s), and `m4d-viewer` stays headless with zero UI/window coupling.

## Testing

- Unit tests of private internals and mocks/stubs of first-party code are banned.
- Every test runs real production code and compares outputs against independent analytical oracles, live boundary decoders, or frozen golden fixtures.
- Three test tiers exist, in order of priority:
  - Full E2E tests (`m4d-app`: `e2e_desktop`, `e2e_vr`): drive real `AppUi` + `egui_wgpu` + `ViewerSession` + `VolumeRenderer` + `VrController` + real SQLite + real TLS/`wss://` with real inputs over real `.m4d` v1 packages and TIFF stacks.
  - Boundary integration tests (`m4d-format`, `m4d-packaging`, `m4d-annotations`, `m4d-render`, `m4d-viewer`, `m4d-video-enc`, `m4d-vr`): verify data/API/protocol seams where schemas can drift (container format & CRC, TIFF/OME-TIFF/ImageJ/MRC packaging, SQLite & CSV annotations, GPU pipelines/picking/NV12/alpha/clip, headless residency/atomic LODs, video encoding, and Rust↔JS VR wire protocol).
  - Golden tests: compact committed fixtures for `.m4d` v1 binary layout, VR wire packets, TrackMate/Napari CSVs, and deterministic `128×128` RGBA8 GPU renders (`M4D_UPDATE_GOLDENS=1` to update).
- Never assert wall-clock performance in debug tests; measure performance in `--release` with `cargo run --release --bin m4d-bench` (GPU timestamp queries, warmup, percentiles, JSON baseline diffing).
- Substitute only external OS surfaces (such as file dialogs), never first-party crates.
- Check `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` at every increment.

## Documentation

- Keep `docs/architecture.md`, `docs/format.md`, `docs/vr.md`, `docs/testing.md`, `docs/state-machines.md`, and `docs/issues.md` concise, factual, and synchronized with the code.
