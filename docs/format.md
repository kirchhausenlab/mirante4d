# `.m4d` v1 Package Format

`.m4d` v1 is a sharded binary viewing-derivative container designed for fast opens over network filesystems and scalability to large 4D volumes.

## Layout

```text
<dataset>.m4d/
├── manifest.json     # Human-readable JSON metadata (format_version: 1)
├── histograms.bin    # Binary u64 histograms + header/CRC32C
├── index.bin         # Seekable coarse-to-fine level directory + 20 B brick records
├── shards/
│   ├── s000000.bin   # Concatenated compressed brick payloads
│   └── ...
└── labels/           # Optional embedded read-only segmentation SQLite files
```

## `manifest.json`

Contains `format_version: 1`, `package_identifier` (UUID), `dataset_name`, `dataset_description`, `dimensions_xyz`, `timepoint_count`, optional `voxel_spacing_micrometers`, optional `preferred_physical_unit` (`Å`, `nm`, `µm`, `mm`, `cm`), optional `time_step_seconds`, optional `glass_reference` (`{ axis: "x" | "y" | "z", angle_deg: -90..=90, flip_z: bool }`, omitted when absent), `intensity_type` (`u8` or `u16`), `brick_core_dim: 64`, `brick_halo: 1`, `levels: [{ dimensions_xyz, scale_xyz }]`, `channels: [{ label, source_type, package_range, source_range, valid_observed_range }]`, `packaged_segmentations: [{ label, relative_path }]`, and `shard_count`.

## `index.bin`

Little-endian binary layout:

- **Header (36 B):** `magic: [u8; 8] = b"M4DIDX01"`, `level_section_count: u64`, `shard_count: u32`, `brick_core_dim: u16 (64)`, `brick_halo: u16 (1)`, `reserved: [u8; 8]`, `header_crc32c: u32`.
- **Level Directory (`level_section_count * 44 B`)**, coarsest-to-fine, followed by `directory_crc32c: u32`:
  - `t: u32`, `c: u32`, `lod: u32`, `gx: u32`, `gy: u32`, `gz: u32`, `file_offset: u64`, `brick_count: u64`, `section_crc32c: u32`.
- **Section Brick Records (`20 B` each)** in `(bz, by, bx)` X-fastest order:
  - `shard_id: u32`, `offset: u64`, `compressed_len: u32`, `min_val: u16`, `max_val: u16`.
  - `compressed_len` packs the brick kind in bits `[31:30]` (`BRICK_KIND_SHIFT = 30`: `BRICK_KIND_NORMAL = 0`, `BRICK_KIND_VOID = 1`, `BRICK_KIND_BOUNDARY = 2`) and the shard payload byte length in bits `[29:0]` (`BRICK_LEN_MASK = 0x3FFF_FFFF`).
  - **`AllVoid`** (`kind == BRICK_KIND_VOID`, written with `payload_len == 0`) encodes a fully masked background brick consuming zero shard bytes, zero reads, and zero GPU atlas/mask slots; renderers and pickers skip it in both normal and inverted modes.
  - **`AllValid` with `payload_len == 0`** encodes an implicit constant brick whose `66³` voxels all equal `min_val` (`== max_val`), consuming zero shard bytes, zero reads, and zero GPU atlas slots.

## `histograms.bin`

Little-endian binary layout (counts valid unmasked voxels only):

- **Header (20 B):** `magic: [u8; 8] = b"M4DHIS01"`, `channel_count: u32`, `bins_per_channel: u32` (`256` for `u8`, `65536` for `u16`), `reserved: u32`.
- **Body:** `channel_count * bins_per_channel` `u64` counts.
- **Trailer (4 B):** `crc32c: u32` over header + body.

## Shards

Each stored brick encodes a `66 × 66 × 66` X-fastest little-endian `u8` or `u16` scalar payload compressed with Zstd (without Zstd's built-in content checksum; integrity uses SIMD CRC32C):

- **`AllValid` brick:** `[zstd(scalar) || crc32c_u32(zstd(scalar))]`.
- **`Boundary` brick:** `[scalar_blob_len: u32 || zstd(scalar) || crc32c_u32(zstd(scalar)) || zstd(mask) || crc32c_u32(zstd(mask))]`, where `scalar_blob_len` is the byte length of `zstd(scalar) || crc32c_u32` and `mask` is the `32,768`-byte (`64³ / 8`) X-fastest packed 1-bit core validity mask (`1 = valid`, `0 = void`). Void voxels and halos inside `Boundary` bricks are pre-filled from valid neighbors during packaging so trilinear filtering never bleeds void values across the mask boundary.
