# `.m4d` v1 Package Format

`.m4d` v1 is Mirante4D's pure sharded binary viewing-derivative container designed for fast sequential opens over network filesystems and scalability to 100K³+ volumes.

## Layout

```text
<dataset>.m4d/
├── manifest.json     # Human-readable JSON metadata (format_version: 1)
├── histograms.bin    # Binary u64 histograms + header/CRC32C
├── index.bin         # Seekable coarse-to-fine level directory + 20 B brick records
├── shards/
│   ├── s000000.bin   # Concatenated [zstd_brick || crc32c_u32] records
│   └── ...
└── labels/           # Optional embedded read-only segmentation SQLite files
```

## `manifest.json`

Contains `format_version: 1`, dataset name/description, UUID identifier, `dimensions_xyz`, `timepoint_count`, optional `voxel_spacing_micrometers`, optional `preferred_physical_unit`, optional `time_step_seconds`, `intensity_type` (`u8` or `u16`), `brick_core_dim: 64`, `brick_halo: 1`, explicit per-level `levels: [{ dimensions_xyz, scale_xyz }]`, `channels` (labels, source encoding & inverse range, nonfinite counts, background provenance), `packaged_segmentations`, and `shard_count`.

## `index.bin`

Little-endian binary layout:

- **Header (36 bytes)**: `magic: [u8; 8] = b"M4DIDX01"`, `level_section_count: u64`, `shard_count: u32`, `brick_core_dim: u16 (64)`, `brick_halo: u16 (1)`, `reserved: [u8; 8]`, `header_crc32c: u32`.
- **Level Directory (`level_section_count * 44 bytes`)**, ordered coarsest-to-fine, followed by `directory_crc32c: u32`:
  - `t: u32`, `c: u32`, `lod: u32`, `gx: u32`, `gy: u32`, `gz: u32`, `file_offset: u64`, `brick_count: u64`, `section_crc32c: u32`.
- **Section Brick Records (`20 bytes` each)** in `(bz, by, bx)` X-fastest order:
  - `shard_id_and_flags: u32` (bits `[31:30]` = `BrickMaskKind`: `0 = AllValid`, `1 = AllVoid`, `2 = Boundary`; bits `[29:0]` = `shard_id`), `offset: u64`, `compressed_len: u32`, `min_val: u16`, `max_val: u16`.
  - **`AllVoid`** (`compressed_len == 0`) encodes a fully masked background brick consuming zero shard bytes, zero reads, and zero GPU atlas/mask slots; renderers and pickers skip it in both normal and inverted modes.
  - **`AllValid` with `compressed_len == 0`** encodes an implicit constant brick whose 66³ voxels all equal `min_val` (`== max_val`), consuming zero shard bytes, zero reads, and zero GPU atlas slots.

## `histograms.bin`

Little-endian binary layout (counts include valid unmasked voxels only):

- **Header (20 bytes)**: `magic: [u8; 8] = b"M4DHIS01"`, `channel_count: u32`, `bins_per_channel: u32` (`256` for `u8`, `65536` for `u16`), `reserved: u32`.
- **Body**: `channel_count * bins_per_channel` `u64` counts.
- **Trailer (4 bytes)**: `crc32c: u32` over header + body.

## Shards

Each non-constant brick stores a `66 * 66 * 66` X-fastest little-endian `u8` or `u16` payload compressed with Zstd, followed immediately by:
- For `AllValid` bricks: a 4-byte little-endian CRC32C of the compressed bytes.
- For `Boundary` bricks: a `32,768`-byte (`64³ / 8`) X-fastest packed 1-bit core validity mask (1 = valid, 0 = void) followed by a 4-byte little-endian CRC32C over the compressed scalar bytes + mask bytes. Void voxels and halos inside `Boundary` bricks are pre-filled from valid neighbors during packaging so trilinear filtering never bleeds void values across the mask boundary.
