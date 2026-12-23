# Mirante4D

A fast desktop app for viewing, exploring, and annotating 3D and 4D microscopy movies on Windows, Mac, and Linux — with optional VR headset support.

Developed by the [Kirchhausen Lab](https://github.com/kirchhausenlab).

## What You Can Do

- **Open large microscopy datasets smoothly:** Convert `.tif`, `.tiff`, `.ome.tif`, or `.mrc` files into Mirante4D's fast `.m4d` format once, then explore them without waiting for files to reload.
- **View 2D slices and 3D volumes together:** Scroll through orthogonal slices, rotate and clip the 3D volume, adjust brightness/contrast and colormaps per channel, and play smoothly through time.
- **Annotate in 2D and 3D:** Paint 3D segmentations and edit tracks, then export them as TIFF or CSV files (compatible with Fiji/ImageJ, Napari, and TrackMate).
- **Explore in VR (optional):** Stream your 3D dataset to a VR headset (such as Meta Quest) over your local Wi-Fi — no headset app installation required.

---

## Download & Run

Mirante4D is a portable app (~10 MB download). It does not require an installer or administrator permissions.

**[Download the latest version from GitHub Releases →](https://github.com/kirchhausenlab/mirante4d/releases/latest)**

### Windows

1. Download **`mirante4d-windows-x86_64.zip`** from the Releases page.
2. Right-click the downloaded `.zip` file and click **Extract All...**.
3. Open the extracted folder and double-click **`Mirante4D.exe`**.

> **First-time security prompt:** Windows may show a *"Windows protected your PC"* popup the first time you open the app. Click **More info**, then click **Run anyway**.

### macOS

1. Download the `.dmg` file for your Mac from the Releases page:
   - **Apple Silicon Mac (M1, M2, M3, M4):** download **`mirante4d-macos-arm64.dmg`**
   - **Older Intel Mac:** download **`mirante4d-macos-x86_64.dmg`**
   - *(Not sure? Click the Apple icon in the top-left corner of your screen → **About This Mac**. Look at **Chip** or **Processor**.)*
2. Double-click the `.dmg` file and drag **Mirante4D** into your **Applications** folder.
3. Open **Mirante4D** from **Applications**.

> **First-time security prompt:** Because Mirante4D is free academic software and is not yet notarized with Apple, macOS may say it cannot verify the developer. To allow it once:
> 1. Click **Done** (or **Cancel**) on the popup.
> 2. Open **System Settings → Privacy & Security** and scroll down to the message about **Mirante4D**.
> 3. Click **Open Anyway**, then confirm. You will only need to do this once.

### Linux

1. Download **`mirante4d-linux-x86_64.tar.gz`** from the Releases page and extract it.
2. Open the extracted folder and double-click **`mirante4d`** (or run `./mirante4d` in a terminal).
3. *(Optional)* Copy `mirante4d.desktop` to `~/.local/share/applications/` to add Mirante4D to your app launcher (`Exec=mirante4d %f`, so either put `mirante4d` on your `$PATH` or update `Exec=` to the extracted binary path).

---

## Quick Start

1. **Open your data:** Launch Mirante4D and click **Open**, or drag and drop a `.tif`, `.ome.tif`, `.mrc`, or `.m4d` file directly onto the window.
2. **Convert TIFF / MRC to `.m4d` (one time):** When opening a raw microscopy file, Mirante4D lets you check the dimensions, channels, and voxel size, then saves a `.m4d` dataset folder. Your original files are never changed, and opening the `.m4d` dataset afterward is fast.
3. **Explore and annotate:** Use the mouse to pan, zoom, and rotate; adjust channel colors and contrast in the side panel; use the bottom bar to play through time; and switch to **Segmentation** or **Tracks** to annotate or export results.
4. **View in VR (optional):** Connect your computer and VR headset to the same Wi-Fi network, click **Enter VR** in Mirante4D, open the shown web address (or scan the QR code) in your headset's browser, accept the local certificate warning, and enter the 6-digit PIN shown on your computer.

## Need Help?

Found a bug, have a question, or want to request a feature? Please [open an issue on GitHub](https://github.com/kirchhausenlab/mirante4d/issues).

---

## For Developers

### Tech Stack

- **Language & Build:** Rust 2024 edition (`cargo`, MSRV 1.96)
- **Graphics:** `wgpu` (Vulkan / Metal / DX12, with GL fallback) + WGSL compute shaders
- **UI & Windowing:** `egui` + `winit` + `rfd`
- **Storage:** `.m4d` v1 sharded brick container (Zstd + hardware SIMD CRC32C) and isolated SQLite databases for Segmentation and Tracks
- **VR / Passthrough AR:** Zero-install local HTTPS + `wss://` WebXR streaming with hardware video encoding (NVENC / VAAPI / VideoToolbox / Media Foundation) and Zstd fallback

### Build & Test from Source

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p m4d-app --bin m4d-app -- /path/to/dataset.m4d
```

To run release GPU/CPU benchmarks:

```sh
cargo run --release --bin m4d-bench
```

### Release Packaging

- **Portable Linux tarball (`glibc 2.28` via Docker):** `bash packaging/linux/build-release.sh` (pass `--native` for a host-glibc build).
- **Automated cross-OS GitHub Releases:** Pushing a `v*` tag triggers [`.github/workflows/release.yml`](.github/workflows/release.yml), building Linux (`glibc 2.28`), macOS (`arm64` + `x86_64` `.dmg`), Windows (`x86_64` `.zip`), and `SHA256SUMS.txt`.
- **Optional macOS signing & notarization:** Configure repository secrets `APPLE_CERT_P12_BASE64`, `APPLE_CERT_PASSWORD`, `APPLE_ID`, `APPLE_TEAM_ID`, and `APPLE_APP_SPECIFIC_PASSWORD` (without them, `.app` bundles are ad-hoc signed automatically).

### Documentation

- [Architecture](docs/architecture.md)
- [`.m4d` v1 Container Format](docs/format.md)
- [State Machines](docs/state-machines.md)
- [VR & Passthrough AR](docs/vr.md)
- [Testing & Benchmarking](docs/testing.md)
- [Open Issues](docs/issues.md)
- [Contributing](CONTRIBUTING.md) · [Security Policy](SECURITY.md) · [License (MIT)](LICENSE)
