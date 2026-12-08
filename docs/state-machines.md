# State Machines & Transition Audit

This document catalogs every explicit and implicit state machine across Mirante4D's eight Rust crates and embedded WebXR JavaScript receiver, defines their states, invariants, and transition tables, and tracks confirmed reachable invalid states and transitions grouped into prioritized remediation issues.

---

## Thread Ownership & Concurrency Boundaries

| Thread / Context | Owned State Machines | Synchronization / IPC Surface |
| --- | --- | --- |
| **Desktop Main Thread** | SM-05 (session handle), SM-06/07 (SQLite stores), SM-08/09 (`VolumeRenderer`, GPU staging), SM-10 (video encoders), SM-12..15 (`ViewerSession`, `ResidencyManager`, `PlaybackController`, `AnnotationBridge`, `ViewerState`), SM-17 (`VrController`, rigs, menu), SM-19/20 (`AppUi`, tabs, modals, dialogs rx) | Single-threaded owner of `wgpu::Device`/`Queue`, `egui`, `ViewerSession`, `VrController`; woken by `EventLoopProxy<UserEvent::VrWake>` |
| **Brick Decode Pool** (`1..=8` OS threads) | SM-11 (`BrickCache` workers) | `crossbeam-channel` unbounded `req_tx`/`res_rx`, `Arc<AtomicU64>` generation, `Arc<PackageReader>` (`Mutex<FdCache>`, `Mutex<BlockCache>`) |
| **Packaging Worker** (1 OS thread per active import) | SM-01 (`PackageWriter`), SM-03 (`run_packaging`) | `Arc<AtomicBool>` cancel, unbounded `progress_rx`/`done_rx`, Rayon parallel pools |
| **Connected Fill Worker** (1 OS thread) | SM-14 (`PendingFillJob` / `find_connected_region`) | `Arc<AtomicBool>` cancel, `Arc<AtomicUsize>` progress, `std::sync::mpsc` result |
| **Native File Dialog Threads** (detached per dialog) | SM-20 (`NativeDialogProvider`) | Unbounded `DialogChannel { tx, rx }`; dropped `rx` discards stale picks |
| **Telemetry Sampler Thread** (1 OS thread) | SM-04 (`TelemetryMonitor`) | `Arc<AtomicBool>` `active`/`stop`, `Arc<(Mutex<u64>, Condvar)>`, `Arc<Mutex<SystemTelemetry>>` |
| **LAN VR Accept & Connection Threads** (1 accept + up to 16 conn threads) | SM-16 (`LanServer` accept + per-WS sessions) | `Arc<AtomicBool>` `shutdown`/`session_stop`, `Arc<AtomicU32>` `active_gen`, `Arc<AtomicUsize>` `active_conns`, `Mutex<Option<Sender<Vec<u8>>>>` `outbound_slot`, `Mutex<Option<Arc<AtomicBool>>>` `active_ws`, unbounded `event_tx`, bounded(8) `out_tx` |
| **Headset Browser Main Thread + Web Worker** | SM-18 (`app.js`, `FramePipelineDecoder`, `XrGlRenderer`, `zstd-worker.js`) | `wss://` binary protocol, WebCodecs `VideoDecoder` async callbacks, `Worker.postMessage` |

---

## Part 1: Explicit and Implicit State Machines

### SM-01: `.m4d` Package Writer & Atomic Publish
- **Kind**: Implicit
- **Location**: `crates/m4d-format/src/package.rs:277-535`, `crates/m4d-format/src/os.rs:72-87`
- **Representation**: `PackageWriter { temp_dir, destination, manifest, target_shard_bytes, current_shard_id, current_shard_offset, current_shard_writer: Option<BufWriter<File>>, sections, zstd_level }`
- **States**: `StagingIdle (writer=None)` -> `WritingShard (writer=Some)` -> `RollingShard` -> `Finalizing` -> `Published` | `AbortedDrop (temp_dir deleted)`.
- **Invariants**:
  - `I01.1`: Every `BrickRecord` in `sections` references valid, flushed bytes at `(shard_id, offset, payload_len)` inside `temp_dir/shards/s{shard_id:06}.bin`.
  - `I01.2`: `current_shard_offset` equals the exact written byte length of the active shard file.
  - `I01.3`: `finish(overwrite=false)` never overwrites an existing destination; `finish(overwrite=true)` never destroys the prior destination unless the replacement is durably published (or restored on failure).
  - `I01.4`: On drop without successful publish, `temp_dir` is removed cleanly and `destination` is untouched.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| — | `create(dest, manifest)` | `manifest.validate()` ok | Create `.<name>.tmp-<uuid>/shards/`, init constant-0 `sections` | `StagingIdle` |
| `StagingIdle` | `write_encoded_brick` (non-const) | — | Open `s{id:06}.bin`, write bytes, advance `current_shard_offset`, record `BrickRecord` | `WritingShard` |
| `WritingShard` | `write_encoded_brick` (rollover) | `offset > 0 && offset + len > target_shard_bytes` | `start_new_shard()` (flush, `id += 1`, `offset = 0`), create new shard, write | `WritingShard` |
| `WritingShard` | `flush_current_shard` | — | Flush `BufWriter` (required before `read_written_brick`) | `WritingShard` |
| `StagingIdle \| WritingShard` | `finish(histograms, overwrite)` | — | Flush active shard, write `index.bin`, `histograms.bin`, `manifest.json`; if `overwrite` remove `destination`; `rename(temp_dir, destination)` | `Published` |
| Any | `Drop` | `temp_dir.exists()` | Close writer, `remove_dir_all(temp_dir)` | `AbortedDrop` |

- **Confirmed Bugs**: [B-25](#b-25-packagewriterfinish-destructive-overwrite-missing-fsyncs--shard-rotation-corruption).

---

### SM-02: `.m4d` Index Reader & Shard FD Cache
- **Kind**: Implicit (`Eager` vs `Lazy` index + FIFO caches)
- **Location**: `crates/m4d-format/src/index.rs:240-450`, `crates/m4d-format/src/package.rs:61-252`
- **Representation**: `IndexReader { eager_body: Option<(u64, Vec<u8>)>, sections, block_cache: Mutex<BlockCache> }`; `PackageReader { fd_cache: Mutex<FdCache> }` (max 64 FDs).
- **States**: `EagerLoaded (body <= 64 MiB)` | `LazyPaged (body > 64 MiB, 4096-record block cache, max 64 blocks)`.
- **Invariants**:
  - `I02.1`: Every `LevelSection` satisfies `gx > 0 && gy > 0 && gz > 0 && gx * gy * gz == brick_count`, unique `(t, c, lod)` keys, and valid CRC32C in both eager and lazy modes.
  - `I02.2`: `lookup()` never panics on any `index.bin` accepted by `IndexReader::open()`.
  - `I02.3`: `fd_cache.files.len() <= 64` and matches `fd_cache.order`.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| — | `IndexReader::open` | Header + dir CRC valid, section byte ranges in bounds | If `body_len <= 64 MiB` read body & verify section CRCs (`EagerLoaded`); else `LazyPaged` | `EagerLoaded \| LazyPaged` |
| `LazyPaged` | `lookup(key)` miss | Valid section & `(bx,by,bz) < (gx,gy,gz)` | Read up to 4096 records, insert under `block_cache` lock (FIFO evict at 64) | `LazyPaged` |
| Any | `PackageReader::shard_file(id)` miss | — | Open `s{id:06}.bin` outside lock, double-check & insert under `fd_cache` lock (FIFO evict at 64) | Same |

- **Confirmed Bugs**: [B-27](#b-27-indexreader-panics-on-malformed-section-geometry--skips-lazy-section-crcs).

---

### SM-03: Packaging Pipeline & Source Inspection
- **Kind**: Explicit (`PackagingPhase`) + implicit cancellation & decoder pool
- **Location**: `crates/m4d-packaging/src/pipeline.rs:110-655`, `tiff_source.rs:74-560`, `mrc_source.rs:140-320`, `background_flood.rs`, `hierarchy.rs`
- **Representation**: `PackagingPhase { Inspecting, Calibrating, Building, Finalizing, Done }`, `cancel: Arc<AtomicBool>`, `TiffDecoderPool { open_count, max_open_files, cache }` with `TiffSlotPermit`.
- **Invariants**:
  - `I03.1`: All non-repeated channels share identical `dimensions_xyz` and `timepoint_count` regardless of row order; `size_c >= 1`, `size_z >= 1`, `size_t >= 1`, and all `plane_map` IFD indices are in bounds.
  - `I03.2`: `Manifest::channels[i].source_range` matches `[quant_min, quant_max]` used during encoding so `package_to_source`/`source_to_package` round-trip accurately.
  - `I03.3`: Setting `cancel = true` promptly aborts all long-running phases and leaves no partial destination package.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| — | `run_packaging` | Non-empty name, dest absent or `overwrite` | Emit `Inspecting`, open all `SourceDataset`s, validate dims & `T` | `Inspecting` |
| `Inspecting` | Sources valid | `!cancel` | Build `t=0` background masks (flood + dilation), calibrate intensity channels | `Calibrating` |
| `Calibrating` | Calibration done | `!cancel` && >= 1 intensity channel | Create `PackageWriter`, build Mode A/B hierarchies `(t, c)` + packaged seg SQLite | `Building` |
| `Building` | All vols & segs done | `!cancel` | Emit `Finalizing`, call `writer.finish(&histograms, overwrite)`, reopen manifest | `Finalizing` -> `Done` |
| Any | `cancel == true` or error | Checked between loops | Return `Err(Cancelled \| ...)`, drop `PackageWriter` (cleans `temp_dir`) | `Aborted` |

- **Confirmed Bugs**: [B-26](#b-26-packaging-timepoint-validation-panic-source-parser-panics--calibration-mismatch).

---

### SM-04: On-Demand Resource Telemetry Sampler
- **Kind**: Implicit
- **Location**: `crates/m4d-format/src/telemetry.rs:56-183`
- **Representation**: `TelemetryMonitor { snapshot: Arc<Mutex<SystemTelemetry>>, active: Arc<AtomicBool>, stop: Arc<AtomicBool>, wake: Arc<(Mutex<u64>, Condvar)>, worker: Option<JoinHandle<()>> }`.
- **States**: `Parked (active=false, stop=false)` <-> `ActiveSampling (active=true, 1 Hz)` -> `Stopped (stop=true, joined)`.
- **Invariants**:
  - `I04.1`: Zero polling CPU when `active == false`; no lost wakeups on `set_active(true)` or `Drop`.
  - `I04.2`: `Drop` joins the worker thread without deadlocking.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| — | `TelemetryMonitor::new` | — | Spawn `m4d-telemetry` thread; parks in `cv.wait` while `!active && !stop && *guard == seen_seq` | `Parked` |
| `Parked` | `set_active(true)` | `prev == false` | Lock `wake`, `*seq += 1`, `cv.notify_one()` | `ActiveSampling` |
| `ActiveSampling` | 1s `cv.wait_timeout` | `active && !stop` | `collect_sample`, store in `snapshot`, wait 1s | `ActiveSampling` |
| `ActiveSampling` | `set_active(false)` | — | `active.swap(false)` (thread parks after current 1s wait/sample) | `Parked` |
| Any | `Drop` | — | `stop = true`, `active = false`, increment `wake` seq + `notify_one()`, `handle.join()` | `Stopped` |

- **Audit Result**: **Verified race-free** (no lost wakeups or deadlocks).

---

### SM-05: Annotation Session Directory, Lockfile & Crash Recovery
- **Kind**: Implicit
- **Location**: `crates/m4d-annotations/src/session.rs:25-189`, `crates/m4d-format/src/os.rs:89-106`, `crates/m4d-viewer/src/annotations.rs:139-271`, `crates/m4d-app/src/app.rs:457-478`
- **Representation**: `AnnotationSessionDir { dir, metadata, _lock: File, clean_exit: bool }`, `AnnotationBridge { session_dir: Option<AnnotationSessionDir>, recoverable: Vec<RecoverableSession>, seg: Option<SegmentationStore>, tracks: Option<TracksStore> }`.
- **States**: `Scanning` -> (`PendingRecovery (recoverable non-empty, stores=None)` | `ActiveLocked (clean_exit=false)`) -> `CleanClosing (clean_exit=true)` -> `Removed` | `CrashedRetained`.
- **Invariants**:
  - `I05.1`: Exclusive OS lock (`session.lock`) is held continuously while inspecting, opening, recovering, or discarding a session directory, and released **before** `remove_dir_all` (required on Windows).
  - `I05.2`: Crashed sessions containing unsaved segmentation **or** tracks are always discovered and never auto-purged.
  - `I05.3`: Recovering a crashed session preserves dirty status so closing/quitting without saving prompts the user.
  - `I05.4`: Failed recovery never clears `recoverable` or leaves `AnnotationBridge` permanently uninitialized (`recoverable.is_empty() && seg.is_none()`).
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Scanning` | `find_recoverable` | Unowned dirs with user seg or tracks exist | Populate `recoverable`, leave `stores = None` | `PendingRecovery` |
| `Scanning` | `find_recoverable` | No recoverable dirs | Auto-purge empty dirs, call `create_new` + `open_stores(load_packaged=true)` | `ActiveLocked` |
| `PendingRecovery` | `recover_session(i)` | Lock acquired & stores open | Open existing SQLite DBs without reloading packaged segs | `ActiveLocked` |
| `PendingRecovery` | `discard_recoverable_and_start_fresh` | — | Discard old dirs, call `create_new` + `open_stores(true)` | `ActiveLocked` |
| `ActiveLocked` | `mark_clean_close` / `ParkedAnnotations::close_clean` | — | Close SQLite stores, set `clean_exit = true`, drop `AnnotationSessionDir` -> `remove_dir_all` | `Removed` |
| `ActiveLocked` | Crash / unclean drop | `clean_exit == false` | OS releases `session.lock`, dir stays on disk for next startup | `CrashedRetained` |

- **Confirmed Bugs**: [B-01](#b-01-crash-recovery-silently-deletes-every-track-only-crashed-session), [B-02](#b-02-lockfile-toctou-races-windows-drop-lock-leak--zombie-dir-resurrection), [B-03](#b-03-recovered-unsaved-sessions-have-empty-dirty_channels--silently-deleted-on-close), [B-04](#b-04-failed-recovery-or-init-silently-bricks-annotations).

---

### SM-06: `SegmentationStore` SQLite + Chunk LRU + Coarse LODs + Undo/Redo + Dirty Set
- **Kind**: Implicit
- **Location**: `crates/m4d-annotations/src/labels.rs`, `label_chunks.rs`, `label_io.rs`, `undo.rs`, `morphology.rs`, `export_tiff.rs`
- **Representation**: SQLite WAL (`channels`, `labels`, `chunks`), `cache: HashMap<LabelChunkKey, CachedLabelChunk>` (limit 256), `lru: VecDeque<(LabelChunkKey, u64)>`, `tick: u64`, `undo: SegUndoHistory` (`max_steps=50`, `max_bytes=256 MiB`), `dirty_channels: HashSet<u32>`.
- **Invariants**:
  - `I06.1`: Every entry in `cache` has a live matching `(key, entry.tick)` in `lru`; cache size stays bounded `<= cache_limit_chunks` without pinning entries permanently.
  - `I06.2`: L0 chunks and coarse LOD `1..N` chunks in SQLite and `cache` stay atomically synchronized across edits, undo, redo, and crashes.
  - `I06.3`: Every foreground voxel (`label_id != 0`) in `chunks` belongs to an existing `channel_id` and existing `label_id`; undo/redo stacks never reference deleted/cleared channels or labels.
  - `I06.4`: `read_only` channels cannot be mutated or dirtied; `locked` labels cannot be modified by brush, fill, morphology, or undo/redo.
  - `I06.5`: `save_atomic` and `export_labels_tiff_*` flush all buffered writes and publish atomically across POSIX and Windows.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Clean` | `create_channel` / `copy_channel` / `upsert_label` / `apply_l0_edits` | Writable channel, valid label | Write SQLite, update `cache` + coarse LODs, push `SegUndoStep` (on chunk edits), insert `channel_id` in `dirty_channels` | `Dirty(UndoAvail)` |
| `Dirty(UndoAvail)` | `undo()` | `undo.can_undo()` | Pop undo -> push redo, write `delta.before` to SQLite, decode to `cache`, rebuild coarse LODs, mark dirty | `Dirty(RedoAvail)` |
| `Dirty(RedoAvail)` | `redo()` | `undo.can_redo()` | Pop redo -> push undo, write `delta.after` to SQLite, decode to `cache`, rebuild coarse LODs, mark dirty | `Dirty(UndoAvail)` |
| Any | `delete_channel` / `clear_all_labels` / `delete_label` | — | Delete SQLite rows (and voxels + coarse LODs atomically on `delete_label`), prune `cache`/`lru`, update `dirty_channels`, purge channel from `undo`/`redo` | `Dirty \| Clean` |
| `Dirty` | `save_atomic` + `mark_all_clean` | — | `VACUUM INTO` temp + rename, clear `dirty_channels` | `Clean` |

- **Confirmed Bugs**: [B-17](#b-17-segmentationstore-lru-permanently-pins-first-256-chunks--0-hit-rate), [B-19](#b-19-unpurged-undoredo-after-deleteclear--id-reuse-causes-cross-channel-corruption--sqlite-crashes), [B-20](#b-20-non-atomic-multi-transaction-edits--pop-before-commit-undoredo), [B-29](#b-29-morphopclose-destroys-adjacent-labels-unflushed-tiff-export--non-atomic-save-paths), [B-30](#b-30-unenforced-read_only-desynced-channel-selection--broken-lod-1-label-picking).

---

### SM-07: `TracksStore` SQLite + Lineage + Undo/Redo + Dirty Set
- **Kind**: Explicit (`TrackUndoOp`) + implicit
- **Location**: `crates/m4d-annotations/src/tracks.rs`, `tracks_io.rs`, `tracks_csv.rs`, `seg_to_tracks.rs`
- **Representation**: SQLite WAL (`track_channels`, `tracks`, `track_points`), `undo: VecDeque<TrackUndoOp>` (`max_undo = 50`), `redo: Vec<TrackUndoOp>`, `dirty_channels: HashSet<u32>`.
- **Invariants**:
  - `I07.1`: Referential integrity: every `track.channel_id` exists in `track_channels`; every `track_point.track_id` exists in `tracks`; every `parent_id` exists in the same channel and is acyclic.
  - `I07.2`: Bulk imports (`import_sqlite`, `import_tracks_csv`, `convert_segmentation_to_tracks`) are atomic, preserve `parent_id` lineage (including forward references), and never corrupt or wipe prior user undo history.
  - `I07.3`: `undo`/`redo` execute atomically in a SQLite transaction and only mutate stacks after commit succeeds; destructive channel clears/deletes purge obsolete undo entries.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Clean \| Dirty` | `create_track` / `delete_track` / `set_point` / `delete_point` / `update_track_metadata` | Track exists & `!locked` | Mutate SQLite, clear `redo`, push `TrackUndoOp` to `undo` (cap 50), mark `channel_id` dirty | `Dirty` |
| `Dirty` | `undo()` / `redo()` | Stack non-empty | Apply inverse/forward SQL ops, move op between `undo` and `redo`, mark dirty | `Dirty` |
| Any | `import_sqlite` / `import_tracks_csv` / `convert_segmentation_to_tracks` | Valid source | Create channel, insert tracks + points | `Clean` (sqlite) / `Dirty` (csv, seg) |
| Any | `delete_channel` / `clear_all_tracks` | — | Delete channel/tracks/points in tx and purge channel from `undo`/`redo` | `Clean \| Dirty` |
| `Dirty` | `save_atomic` + `mark_all_clean` | — | `VACUUM INTO` temp + rename, clear `dirty_channels` | `Clean` |

- **Confirmed Bugs**: [B-18](#b-18-tracksstore-import_sqlite-destroys-all-points-on-undoredo-and-drops-parent_id-non-atomic-csvseg-imports), [B-19](#b-19-unpurged-undoredo-after-deleteclear--id-reuse-causes-cross-channel-corruption--sqlite-crashes), [B-20](#b-20-non-atomic-multi-transaction-edits--pop-before-commit-undoredo), [B-29](#b-29-morphopclose-destroys-adjacent-labels-unflushed-tiff-export--non-atomic-save-paths).

---

### SM-08: `VolumeRenderer`, `ScalarAtlas`, `MaskPool`, `LabelAtlas`, `GpuPageTable` & `RenderCache`
- **Kind**: Implicit
- **Location**: `crates/m4d-render/src/{renderer,atlas,mask_pool,label_atlas,brick_dir,render_volume,context,target}.rs`
- **Representation**:
  - `ScalarAtlas`: `pages (0..=8)`, `free_slots`, `resident: HashMap<BrickKey, (ResidentSlot, u64)>`, `lru`, `pinned`, `mask_pool: MaskPool { initialized, capacity_slots, free_slots }`, `generation: u64`.
  - `LabelAtlas`: `pages (0..=4)`, `free_slots`, `resident`, `lru: VecDeque<BrickKey>`, `page_table`, `palette_buffer`, `enabled`, `label_lod_{2d,3d}`, `generation: u64`.
  - `VolumeRenderer`: `page_table: GpuPageTable { generation, content_version }`, `channel_buffer { capacity, generation }`, `cache: RefCell<RenderCache { atlas_bg, label_bg, volume_bgs (cap 8), sp3d_slots, scalar_dir, label_dir }>`.
- **Invariants**:
  - `I08.1`: `VolumeRenderer::page_table` and `DirectBrickDir` only ever point to live slots in `ScalarAtlas` and an initialized `MaskPool` when `ENTRY_RESIDENT_MASKED` entries exist.
  - `I08.2`: Any eviction of a pinned brick, `clear()`, or budget reallocation invalidates external residency caches (e.g. bumps `generation`).
  - `I08.3`: `LabelAtlas::lru` never evicts an MRU re-uploaded chunk due to stale duplicates, and page-allocation OOM falls back to LRU eviction when `pages.len() > 0`.
  - `I08.4`: `RenderCache` does not retain destroyed `OffscreenTarget` textures indefinitely across resizes.
- **Transition Table**:

| Component | Event | Guard | Action | Generation / State Change |
| --- | --- | --- | --- | --- |
| `ScalarAtlas` | `upload_brick` (hit) | `key` in `resident` | Bump `clock`, push LRU | Unchanged |
| `ScalarAtlas` | `upload_brick` (miss) | Free slot or `pages < max_pages` or evictable | Optional `mask_pool` grow/evict, allocate/evict slot, `write_texture`, insert `resident` | `generation += 1` if page added or `mask_pool` grew (**BUG**: not on pinned eviction) |
| `ScalarAtlas` | `resize_budget` | Geometry changes or `new_max_pages < pages.len()` | Replace `*self` with empty `ScalarAtlas` | `generation += 1` (**BUG**: `VolumeRenderer::page_table` left stale) |
| `LabelAtlas` | `upload_chunk` (all-0) | `key` in `resident` | Remove from `resident`, return slot to `free_slots` | Leaves stale `key` in `lru` (**BUG**) |
| `LabelAtlas` | `upload_chunk` (non-0) | Miss | Pop `free_slots` -> allocate page -> pop `lru` | `generation += 1` on page alloc |
| `RenderCache` | `render_slice` / `render_volume` | Generation keys changed | Rebuild `atlas_bg` / `label_bg` / `volume_bgs` / `DirectBrickDir` | Syncs bind groups to current buffers/views |

- **Confirmed Bugs**: [B-05](#b-05-gpu-atlas-pinned-slot-oversubscription--live-vram-corruption--livelock), [B-40](#b-40-volumerendererresize_atlas_budget-leaves-page_table--directbrickdir-stale), [B-41](#b-41-labelatlas-lru-evicts-mru-chunks--page-oom-fails-permanently), [B-43](#b-43-rendercache-vram-retention-leak-adapter-limit-validation--shared-pass-uniforms).

---

### SM-09: GPU Staging Readback & `GpuPassTimer`
- **Kind**: Implicit
- **Location**: `crates/m4d-render/src/nv12.rs:449-470`, `crates/m4d-render/src/profiler.rs:3-134`, `crates/m4d-render/src/alpha_pack.rs`
- **Representation**: Staging `wgpu::Buffer` (`Unmapped` <-> `PendingMap` -> `Mapped`), `GpuPassTimer { passes: Vec<(&'static str, u32, u32)>, max_passes }`.
- **Invariants**:
  - `I09.1`: Every `map_async` that completes `Ok` is paired with `buffer.unmap()` on all exit paths (including `get_mapped_range` errors).
  - `I09.2`: `GpuPassTimer::passes` is cleared on both success and failure of `resolve_and_read`, and `alloc_pair` returns `None` rather than panicking at `max_passes`.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Idle (passes=[])` | `render_pass_writes` / `compute_pass_writes` | `passes.len() < max_passes` | Allocate `(2i, 2i+1)` query pair | `Recording` |
| `Recording` | `resolve_and_read` | `passes.len() > 0` | Resolve queries -> copy to `staging_buf` -> `map_async` -> `poll(Wait)` -> read -> `unmap` -> `passes.clear()` | `Idle` (or wedged `Mapped`+non-empty `passes` on error — **BUG**) |
| `Unmapped` | `read_staging_buffer` | — | `map_async` -> `poll(Wait)` -> `get_mapped_range` -> copy -> `unmap` | `Unmapped` (or wedged `Mapped` on `get_mapped_range` error — **BUG**) |

- **Confirmed Bugs**: [B-42](#b-42-persistent-staging-buffers-wedged-mapped--gpupasstimer-panics-on-erroroverflow).

---

### SM-10: Hardware Video Encoders (`NVENC`, `VA-API`, `VideoToolbox`, `MediaFoundation`, `Lossless`)
- **Kind**: Implicit
- **Location**: `crates/m4d-video-enc/src/{nvenc,vaapi,videotoolbox,mediafoundation,lossless}.rs`
- **Representation**: `VideoEncoder` trait implementations holding native FFI session handles, DPB reference surface/frame counters (`pending_idr`, `frame_idx`/`gop_frame_num`, `ref_slot`, `prev_poc`), and staging/COM/VA/CF buffers.
- **States**: `Uninitialized` -> `Ready(pending_idr=true)` <-> `Encoding` <-> `Reconfiguring` -> `Dropped`.
- **Invariants**:
  - `I10.1`: `pending_idr` is cleared only **after** an IDR frame is successfully encoded and returned with non-empty bitstream data.
  - `I10.2`: Every partial error during `new`, `encode_nv12`, or `reconfigure` cleans up allocated FFI buffers/COM handles/picture states and leaves the encoder in a valid or safely droppable state without aliasing UB or async callback UAF.
  - `I10.3`: Emitted H.264/HEVC bitstreams maintain valid monotonic POC/frame_num/DPB state and accurate `is_keyframe` flags.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Uninitialized` | `new(cfg)` | `cfg.validate()` & HW available | Load FFI, create session/surfaces/buffers, `pending_idr = true` | `Ready(pending_idr=true)` |
| `Ready` | `encode_nv12(nv12, force_idr)` | `nv12.len() >= w*h*3/2` | Upload NV12, submit IDR or P picture, sync/lock output, advance DPB, clear `pending_idr` if IDR succeeded | `Ready(pending_idr=false)` |
| `Ready` | `force_idr()` | — | `pending_idr = true` | `Ready(pending_idr=true)` |
| `Ready` | `reconfigure(cfg)` | `cfg.validate()` | Reconfigure in-place (NVENC within max dims) or recreate session, `pending_idr = true` | `Ready(pending_idr=true)` |
| Any | `Drop` | — | Drain/invalidate async callbacks, destroy buffers/surfaces/session/context | `Dropped` |

- **Confirmed Bugs**: [B-21](#b-21-videotoolboxencoder-aliasing-ub-async-callback-raceuaf--silent-corrupt-packets), [B-22](#b-22-mediafoundationencoder-com-leaks--keyframe-corruption-on-need_more_input), [B-23](#b-23-vaapiencoder-h264-poc-wrap-corruption-vabuffer-leaks--unclosed-vabeginpicture), [B-24](#b-24-nvencencoder-lost-idr-zombie-reconfigure-state--null-slice-ub).

---

### SM-11: `BrickCache` Async Decode Pool & RAM Cache
- **Kind**: Implicit
- **Location**: `crates/m4d-viewer/src/brick_cache.rs:38-376`
- **Representation**: `cache: HashMap<BrickKey, CachedBrick>`, `lru: VecDeque<(BrickKey, u64)>`, `tick: u64`, `in_flight: HashSet<BrickKey>` (cap 1024), `generation: Arc<AtomicU64>`, `req_tx: Option<Sender<DecodeRequest>>`, `res_rx: Receiver<DecodeResult>`, `workers: Vec<JoinHandle<()>>`.
- **Invariants**:
  - `I11.1`: Every key inserted into `in_flight` terminates (either returns `DecodeResult` or error-completion removing it from `in_flight`, or is cleared by `cancel_stale_requests`).
  - `I11.2`: `ram_used_bytes == sum(cache.values().byte_size)`; `published.keys` remain pinned against RAM eviction (including during `resize_ram_budget`).
- **Transition Table**:

| From (per key) | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Uncached` | `submit_keys` (Void/Const) | Index hit | Inline `insert_cached(Void\|Constant)` | `Cached` |
| `Uncached` | `submit_keys` (Raw) | `in_flight.len() < 1024` | Insert `in_flight`, send `DecodeRequest(epoch, key)` | `InFlight` |
| `InFlight` | Worker success + `drain_decoded` | `req.generation >= epoch` | Remove `in_flight`, `insert_cached(RawBytes)` | `Cached` |
| `InFlight` | Worker lookup/read error | — | **BUG**: worker sends nothing; key stays stuck in `in_flight` forever | `InFlight` (leaked!) |
| `InFlight` | `cancel_stale_requests` | — | `generation += 1`, `in_flight.clear()` | `Uncached` |
| `Cached` | `evict_ram_to_budget(pinned)` | `ram_used > budget && !pinned` | Remove from `cache`, subtract `byte_size` | `Uncached` |

- **Confirmed Bugs**: [B-06](#b-06-brickcache-permanent-in_flight-leak--decodeplayback-deadlock-on-io-error), [B-08](#b-08-residency-ram-budget-eviction-atlas-shrink-oom-thrash--slice-fallback-bugs).

---

### SM-12: `ResidencyManager` Atomic Presentation, Pinning Regimes & Settled Cache
- **Kind**: Implicit
- **Location**: `crates/m4d-viewer/src/residency.rs`, `residency_gpu.rs`, `compile.rs`, `stereo_session.rs`
- **Representation**: `published: Option<PublishedPresentation>`, `published_epoch: u64`, `last_published_tail_lod`, `last_atlas_state: (gen, cap, empty)`, `last_pin_key: Option<(plan_sig, horizon_sig, epoch, is_playing)>`, `last_allow_target_upload`, `last_coarse_pinned`, `cached_gpu_horizon_count`, `cached_fittable_tail`, `last_settled: Option<(plan_sig, horizon_sig, epoch, ResidencyPublishReport)>`.
- **States**: `Unpublished` -> `CoarseFallback` -> `TargetPublished` -> `TargetPlusTailWarming` -> `Settled (last_settled=Some)`.
- **Pinning Regimes** (`update_gpu_pins`):
  1. `Coexist`: `pub_non_const + target_non_const <= cap` -> pin `published + coarse? + target + tail + horizon`; `allow_target_upload = true`.
  2. `CoarseBridge`: `!is_playing && coarse_lod && pub + coarse <= cap` -> pin `published + coarse`; `allow_target_upload = false`.
  3. `HardSwap`: `is_plan_target_ram_ready(current)` -> drop `published`, clear GPU page table, pin `target + tail`; `allow_target_upload = true`.
  4. `HoldWait`: otherwise -> pin `published`; `allow_target_upload = false`.
- **Invariants**:
  - `I12.1`: Uploaded bricks in a tick never exceed available capacity alongside pinned `published` + `current` bricks.
  - `I12.2`: `FrameBrickPlan::signature_hash` uniquely reflects all slice and volume bricks so `last_settled` and `last_pin_key` never falsely hit on changed brick sets.
  - `I12.3`: `last_pin_key` invalidates whenever `atlas_capacity` changes; `last_settled` invalidates whenever RAM cache evicts published bricks.
  - `I12.4`: Slice fallback to `prev` (`published`) only triggers when `prev` spatially covers the requested slice plane.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Settled` | `stage_and_publish` | `decoded==0 && atlas_state==last && sigs+epoch match` | Return cached `ResidencyPublishReport` | `Settled` |
| Any | `stage_and_publish` | `atlas_state != last_atlas_state` | `detect_stale_atlas`: if any published resident brick missing, drop `published` & clear page table | `Unpublished` |
| `Unpublished \| CoarseFallback` | `stage_and_publish` | `resolve_presentation` returns `Some(cand)` | `commit_presentation`: rebuild GPU page table, `published_epoch += 1`, clear `last_pin_key`/`last_settled` | `CoarseFallback \| TargetPublished` |
| `TargetPublished` | `stage_and_publish` | `missing==0 && !tail_warming && (!playing \|\| horizon_ready) && at_target_lods` | Store `last_settled` | `Settled` |
| `TargetPublished \| Settled` | `try_publish_staged_plan` (playback step) | Next horizon plan GPU-ready | Pin next + remaining horizon, `commit_presentation` | `TargetPublished` |

- **Confirmed Bugs**: [B-05](#b-05-gpu-atlas-pinned-slot-oversubscription--live-vram-corruption--livelock), [B-07](#b-07-framebrickplansignature_hash-omits-interior-slice-bricks--permanent-black-holes), [B-08](#b-08-residency-ram-budget-eviction-atlas-shrink-oom-thrash--slice-fallback-bugs).

---

### SM-13: `PlaybackController`
- **Kind**: Explicit (`PlaybackPhase`)
- **Location**: `crates/m4d-viewer/src/playback.rs:15-301`, `session.rs:293-301, 476-573`, `stereo_session.rs:227-328`
- **Representation**: `PlaybackPhase { Stopped, Preparing, Advancing, Delayed }`, `fps`, `looping`, `direction`, `preference`, `prefetch_depth`, `next_deadline: Option<Instant>`.
- **Invariants**:
  - `I13.1`: `timepoint_count <= 1 => phase == Stopped`.
  - `I13.2`: All intensity channels hidden `=> phase == Stopped`.
  - `I13.3`: Any view/demand change while playing calls `reprepare()` so horizon readiness reflects the new demand.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Stopped` | `play` / `toggle` | `timepoint_count > 1 && any_channel_visible` (**BUG**: unguarded) | `next_deadline = None` | `Preparing` |
| `Preparing` | `advance_ready` | `horizon_ready && timepoint_count > 1` | `next_deadline = Some(now + interval)` | `Advancing` |
| `Advancing` | `advance_ready` | `now >= deadline && next_t.is_some() && next_ready` | `next_deadline = Some(now + interval)`, emit `Some(next_t)` | `Advancing` |
| `Advancing` | `advance_ready` | `now >= deadline && next_t.is_some() && !next_ready` | — | `Delayed` |
| `Delayed` | `advance_ready` | `next_t.is_some() && next_ready` | `next_deadline = Some(now + interval)`, emit `Some(next_t)` | `Advancing` |
| `Advancing \| Delayed` | `advance_ready` | `!looping && next_t.is_none()` | `pause()` | `Stopped` |
| `Advancing \| Delayed` | `reprepare` (direction/pref/cache/seek/demand change) | `is_playing()` | `next_deadline = None` | `Preparing` |
| Any | `pause` / `park` / all channels hidden | — | `next_deadline = None` | `Stopped` |

- **Confirmed Bugs**: [B-33](#b-33-playback-trapped-in-preparing-on-1-timepoint-datasets-hidden-channel-bypass--demand-desync).

---

### SM-14: `ViewerSession` Lifecycle, Active Brush Stroke, Async Fill & Label GPU Sync
- **Kind**: Implicit
- **Location**: `crates/m4d-viewer/src/{session,session_lifecycle,annotations,annotations_edit,annotations_gpu,seg_stroke}.rs`
- **Representation**:
  - Session lifecycle: `ViewerSession` <-> `ParkedSession` (`ViewerSession::park` / `ViewerSession::resume`) -> `close_clean`.
  - Active stroke: `AnnotationBridge::active_stroke: Option<ActiveSegStroke { panel, params, locked, last_voxel, touched_l0, pending_gpu }>`.
  - Async fill: `AnnotationBridge::pending_fill: Option<PendingFillJob { params, cancel, progress, rx, worker }>`.
  - GPU label sync: `dirty_chunks`, `palette_dirty`, `full_sync_needed`, `last_synced_t/ch`, `synced_label_lods`, `cached_*`.
- **Invariants**:
  - `I14.1`: `ViewerSession::resume` validates `package_identifier` and clamps/reconciles channel & timepoint state if the on-disk `.m4d` package changed while parked.
  - `I14.2`: `active_stroke` and `pending_fill` are mutually consistent with SQLite mutations: channel/label deletes, clear-all, undo/redo, timepoint switches, playback advance, and VR enter/exit cancel or commit them cleanly; `Drop` cancels & joins `pending_fill`.
  - `I14.3`: Full GPU label resync (`full_sync_needed`) re-applies uncommitted `active_stroke.touched_l0` preview chunks; `compute_coarse_preview` includes all prior `touched_l0` chunks for LOD 2+ siblings.
  - `I14.4`: `active_label_id` and `active_track_id` always belong to `active_seg_channel` / `active_track_channel`.
- **Transition Table (Active Stroke & Async Fill)**:

| Machine | From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- | --- |
| Stroke | `Idle` | `begin_seg_stroke*` | Writable channel, valid label | Stamp initial point into `touched_l0` + `pending_gpu` | `Active` |
| Stroke | `Active` | `move_seg_stroke` | `dist >= 0.2` | Lerp stamp into `touched_l0`, compute coarse preview -> `pending_gpu` | `Active` |
| Stroke | `Active` | `finish_seg_stroke(false)` | — | If `!touched_l0.is_empty()` call `seg.apply_l0_edits` -> `dirty_chunks` | `Idle` |
| Stroke | `Active` | `finish_seg_stroke(true)` | — | Discard `touched_l0`, `full_sync_needed = true` | `Idle` |
| Fill | `Idle` | `start_fill_at` | `pending_fill.is_none()` & valid target | Spawn worker thread running `find_connected_region` | `Running` |
| Fill | `Running` | `poll_pending_fill` (Ok) | Result ready | Take job; apply `apply_connected_region` if not canceled/rejected | `Idle` |
| Fill | `Running` | `cancel_pending_fill[_and_wait]` | — | Set `cancel = true` (+ join worker on `_and_wait`) | `Idle` |

- **Confirmed Bugs**: [B-28](#b-28-async-fill--active-brush-stroke-races-lod-2-preview-corruption--mid-stroke-wipe), [B-30](#b-30-unenforced-read_only-desynced-channel-selection--broken-lod-1-label-picking), [B-37](#b-37-multi-tab-rollback-blank-screen--unvalidated-session-resume).

---

### SM-15: `ViewerState` Reducer — Focus ROI, Measurement, Layout, Camera↔Slice & 3D Motion Settle
- **Kind**: Explicit (`LayoutMode`, `ChannelSelection`, `SegTool`, `TrackTool`) + implicit
- **Location**: `crates/m4d-viewer/src/{state,commands,focus,camera_state,session}.rs`
- **Representation**: `FocusRoiState { bounds, draft_bounds, has_box, editing, active, show_box }`, `MeasurementState { active, point_a, point_b }`, `layout` / `previous_multi_layout` / `active_panel`, `is_interacting: bool` + `motion_3d_until: Option<Instant>`, `dirty_panels: [bool; 4]`, `hover_dirty_3d: bool`.
- **Invariants**:
  - `I15.1`: `focus_roi.editing` and `measurement.active` are mutually exclusive; leaving `editing` (by any command) or releasing drag commits/clears `draft_bounds` so displayed box equals effective focus clip.
  - `I15.2`: Any command mutating `camera.target_world` marks `PanelKind::Volume3D` dirty; `active_panel` always refers to a panel visible in `state.layout`.
  - `I15.3`: `motion_3d_until` always settles back to `1.0×` full resolution using caller-supplied `now` and schedules a repaint for its expiry.
- **Transition Table (Focus ROI)**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `None` | `SetFocusRoiEditing(true)` | — | `editing = true`, `measurement.active = false` | `EditingEmpty` |
| `EditingEmpty \| BoxDefined` | `SetFocusRoiBounds` / `PlaceFocusRoiAt` / `CopyClipToFocusRoi` | — | Set `bounds`, `has_box = true`, `draft_bounds = None` | `BoxDefined` |
| `BoxDefined` | `SetFocusRoiActive(true)` | `has_box` | Commit draft, `active = true`, `editing = false`, frame camera & center slices | `Active` |
| `Active` | `SetFocusRoiDraftBounds` | Dragging | `draft_bounds = Some(clamped)` | `ActiveDraft` |
| `ActiveDraft` | `CommitFocusRoiBounds` / `SetFocusRoiEditing(false)` | — | `bounds = draft`, `draft_bounds = None` | `Active` |
| `Active \| ActiveDraft` | `SetFocusRoiActive(false)` | — | `active = false`, `draft_bounds = None` | `BoxDefined` |
| Any | `ClearFocusRoi` | — | Reset all flags & default `bounds` | `None` |

- **Confirmed Bugs**: [B-31](#b-31-repaint-scheduler-drops-motion-settle-clobbers-needs_repaint--freezes-vr-screen), [B-34](#b-34-slice-navigation-moves-3d-camera-without-dirtying-volume3d--hidden-active_panel), [B-44](#b-44-focus-roi-draft_bounds-leaks--dual-range-slider-stuck-handle).

---

### SM-16: `LanServer` Transport, Pairing, Takeover & `CreditPipeline` Flow Control
- **Kind**: Explicit (`LanEvent`, `VrBackendEvent`) + implicit
- **Location**: `crates/m4d-vr/src/lan/{server,pipeline,tls}.rs`, `crates/m4d-vr/src/backend.rs`
- **Representation**:
  - `LanServer`: `shutdown`, `active_conns (cap 16)`, `active_ws`, `active_gen`, `outbound_slot`, `event_tx`, per-WS `paired_gen: Option<u32>`, `session_stop`, `out_tx/out_rx (cap 8)`.
  - `CreditPipeline`: `generation`, `next_frame_seq`, `next_menu_seq`, `in_flight_frames (cap 2)`, `in_flight_menu (cap 1, 33ms cooldown)`, `last_acked_frame`, `shown_timepoint`, `shown_placement_seq`, `pending_idr`, 1500ms watchdog.
- **Invariants**:
  - `I16.1`: `active_ws`, `active_gen`, and `outbound_slot` transition atomically under one lock; a displaced connection `gen=g` can never clear `outbound_slot` of `gen > g` or kill itself on duplicate `PairRequest`.
  - `I16.2`: All `LanEvent`s (`ClientDisconnected`, `PoseInput`, `SessionEvent`, `FrameAck`, `RequestIdr`) are filtered against the current `pipeline.generation()`, and outbound packets use `pipeline.generation()`.
  - `I16.3`: Stereo/menu credits are released on send failure, reset on new XR sessions (`SessionEvent 1/2/4/5`), and never advance backwards on out-of-order ACKs; any dropped encoded video frame triggers `force_idr`.
  - `I16.4`: `CTRL_DISCONNECT` is flushed before closing sockets on `LanServer::drop`; cached TLS certs regenerate before expiry.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Listening` | TCP accept + TLS + WS upgrade | `active_conns < 16` | Spawn conn thread with `PAIR_TIMEOUT = 5s` | `WsUnpaired` |
| `WsUnpaired` | `PairRequest` (valid PIN) | Constant-time PIN match | Stop prev WS, `gen += 1`, send `PairResponse(true)`, set `outbound_slot`, emit `ClientPaired(gen)` | `WsPaired(gen)` |
| `WsUnpaired` | `PairRequest` (bad PIN) or 5s timeout | — | Sleep 500ms (bad PIN), send `PairResponse(false)`, close WS | `Closed` |
| `WsPaired(g)` | Takeover / `shutdown` / IO err / `Close` | — | Clear `outbound_slot` if still `g` (**BUG**: TOCTOU), emit `ClientDisconnected(g)` | `Closed` |
| `CreditReady` | `acquire_frame_seq` | `in_flight.len() < 2` | Push `(seq, now)` | `CreditInFlight` |
| `CreditInFlight` | `on_ack(gen, frame_seq, ...)` | `gen == self.generation` | Pop `<= frame_seq`, update `shown_timepoint`/`shown_placement_seq`, clear `in_flight_menu` if `menu_seq >= pending` | `CreditReady` |
| `CreditInFlight` | `check_watchdog(now)` | `elapsed >= 1500ms` | Clear `in_flight_frames` / `in_flight_menu`, `pending_idr = true` | `CreditReady` |

- **Confirmed Bugs**: [B-09](#b-09-lanserver-toctou-race-blackholes-streaming-on-takeover--duplicate-pairrequest-self-destruct), [B-10](#b-10-unfiltered-vr-generations-tear-down-new-sessions--emit-cross-generation-packets), [B-11](#b-11-vr-flow-control-dropped-frame-corrupts-dpb-menu-credit-leak--15s-vr-ar-switch-freeze), [B-12](#b-12-vrcontrollerstop-drops-ctrl_disconnect--js-onclose-traps-headset-in-xr).

---

### SM-17: `VrController`, `StereoPipeline`, Rigs, `VrAuthoringState`, `VrInputRouter` & `VrMenuSurface`
- **Kind**: Explicit (`VrSessionState`, `VrSliceMode`, `KeyboardLayout`) + implicit
- **Location**: `crates/m4d-vr/src/{lib,session,stereo,rig,slice,authoring,input}.rs`, `menu/{mod,keyboard}.rs`
- **Representation**:
  - `VrSessionState { Idle, Pairing, Connecting, Active, Suspended, Fault(String) }`.
  - `StereoPipeline { hw_encoder, lossless, active_backend, active_codec, active_eye_size, encoder_dirty, last_motion }`.
  - `DatasetRig { initialized, placement_seq, last_ref_reset_seq, grab: Option<ActiveGrab>, cancel_latched }`.
  - `VrSliceRig { mode: Off|ClipAndSlice|ClipOnly|SliceOnly, placing_active, place_wait_release, initialized }`.
  - `VrAuthoringState { prev_right_trigger, seg_stroke_active, seg_cancel_latched, active_track_drag, track_cancel_latched }`.
  - `VrMenuSurface { visible, dirty, prev_trigger_down, last_pointer, last_hash, keyboard: VirtualKeyboard }`.
- **Invariants**:
  - `I17.1`: Stereo rendering and authoring only execute when `state == Active`; `Suspended` and `Fault` halt streaming/authoring until explicitly resumed/recovered.
  - `I17.2`: Every exit/disconnect/session-end (`stop`, `Disconnected`, `SessionEvent(3/5)`) cancels active authoring strokes/track drags and resets transient gesture/button latches (`grab`, `placing_active`, `prev_*`).
  - `I17.3`: Mutual exclusion of right-hand trigger across Menu, Dataset Grab, Slice Placement/Drag, and Authoring (confirming slice placement consumes the trigger press).
  - `I17.4`: Active authoring stroke/drag is canceled if `timepoint` or `placement_seq` changes mid-gesture; `prefs.passthrough` stays synchronized with `passthrough_active`.
- **Transition Table (`VrSessionState`)**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Idle` | `start_lan*` / `start_with_backend` | Bind & GPU init ok | Create `ActiveVr` | `Pairing` |
| `Pairing` | `Paired(gen, caps)` | — | Set client caps, `menu.force_reupload()`, `request_idr()`, clear stale pose (**BUG**: missing) | `Connecting` |
| `Connecting \| Suspended` | `Pose` or `SessionEvent(1\|2\|4)` | — | Update `latest_pose`/`passthrough_active`, IDR + menu reupload on `1/2/4` | `Active` |
| `Active` | `SessionEvent(3)` | — | Pause streaming & cancel active authoring (**BUG**: keeps streaming!) | `Suspended` |
| `Active \| Suspended` | `SessionEvent(5)` | — | Clear `latest_pose`, cancel authoring/gestures (**BUG**: authoring not canceled) | `Connecting` |
| `Active` | `render_and_encode` `Err` | — | Release seq, record fault (**BUG**: immediately overwritten back to `Active` on next pose/tick!) | `Fault(msg)` |
| Any | `Disconnected(gen)` | `gen == active` (**BUG**: unchecked) | Cancel authoring, clear `latest_pose`/`passthrough_active` | `Pairing` |
| Any | `stop()` | — | Cancel authoring (**BUG**: missing), send `CTRL_DISCONNECT`, drop `ActiveVr` | `Idle` |

- **Confirmed Bugs**: [B-10](#b-10-unfiltered-vr-generations-tear-down-new-sessions--emit-cross-generation-packets), [B-11](#b-11-vr-flow-control-dropped-frame-corrupts-dpb-menu-credit-leak--15s-vr-ar-switch-freeze), [B-12](#b-12-vrcontrollerstop-drops-ctrl_disconnect--js-onclose-traps-headset-in-xr), [B-35](#b-35-vr-faultsuspended-oscillation-uncanceled-authoring-on-exitrecenter--incomplete-disconnect-resets), [B-36](#b-36-vr-slice-confirm-fires-authoring-passthrough-desync-menu-drop-keyboard-trap--hw-encoder-thrash).

---

### SM-18: WebXR Browser Receiver (`app.js`, `FramePipelineDecoder`, `zstd-worker.js`, `XrGlRenderer`)
- **Kind**: Implicit
- **Location**: `crates/m4d-vr/receiver/{app,decode,zstd-worker,gl}.js`
- **Representation**:
  - Connection/XR globals: `ws`, `generation`, `xrSession`, `xrRefSpace`, `isArMode`, `renderer`, `overlay`, `shownFrameSeq`, `shownTimepoint`, `shownPlacementSeq`, `shownMenuSeq`, `ackDirty`.
  - `FramePipelineDecoder`: `decoder: VideoDecoder | null`, `activeCodec`, `awaitingKeyframe`, `lastSubmitMs`, `lastOutputMs`, `ring: Map`, `alphaBySeq: Map`, `pendingVideo: Map`.
  - `zstd-worker.js`: `wasmPromise`.
- **Invariants**:
  - `I18.1`: At most one active `WebSocket` and one active `XRSession` exist; stale socket/session/decoder callbacks are ignored via identity & `generation` checks.
  - `I18.2`: Sequence counters (`shownFrameSeq`, `shownMenuSeq`, `ackDirty`) and decoder maps (`ring`, `alphaBySeq`, `pendingVideo`) reset cleanly on reconnect and XR restart; frames emit monotonically (`seq > shownFrameSeq`).
  - `I18.3`: All receiver maps (`ring`, `alphaBySeq`, `pendingVideo`) are strictly bounded; `alpha` jobs are not queued for dropped non-keyframes.
  - `I18.4`: `checkWatchdog()` never re-trips before a frame is actually submitted to a freshly reset decoder; transient `zstd.wasm` fetch failures clear `wasmPromise` so subsequent loads recover.
- **Transition Table**:

| From | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Disconnected` | `connectWs()` | 6-digit PIN | Open `wss:///ws`, send `PairRequest` on open | `Pairing` |
| `Pairing` | `MSG_PAIR_RESP(accepted)` | — | Set `generation`, enable VR/AR buttons | `Paired` |
| `Paired` | `startXrSession(mode)` | `navigator.xr` | End old `xrSession`, request session, init GL + `local-floor`, `resetDecoder()`, send `SessionEvent(1\|2)` | `InXr(VR\|AR)` |
| `InXr` | `MSG_CTRL_CMD(1\|2)` | Mode differs | `requestModeSwitch`: end `xrSession`, call `startXrSession` | `InXr(AR\|VR)` or `Paired` |
| `InXr` | `MSG_CTRL_CMD(3)` or `ws.onclose` | — | End `xrSession`, send `SessionEvent(5)` | `Paired` / `Disconnected` |
| `DecoderIdle` | `submitStereo` (H264/HEVC) | `isKey \|\| !awaitingKeyframe` | Configure `VideoDecoder` if needed, `decode(chunk)` | `Decoding` |
| `Decoding` | `VideoDecoder.error` or 1200ms watchdog | — | `resetDecoder()`, send `RequestIdr` | `AwaitingKey` |

- **Confirmed Bugs**: [B-12](#b-12-vrcontrollerstop-drops-ctrl_disconnect--js-onclose-traps-headset-in-xr), [B-13](#b-13-js-receiver-stale-seq-acks-on-reconnect--out-of-order-frame-regression), [B-14](#b-14-js-framepipelinedecoder-watchdog-loop-unbounded-alphabyseq-leak--stale-decoder-callbacks), [B-15](#b-15-js-zstd-worker-poisoned-wasmpromise-leaked-wasm-allocs--swallowed-errors), [B-16](#b-16-js-receiver-duplicate-ws-race-zombie-xrsession-leak--disposed-gl-mesh-load).

---

### SM-19: Desktop Event Loop, Repaint Scheduler, Multi-Tab Manager & Confirmation Guards
- **Kind**: Explicit (`TabContent`, `PendingTabOp`, `TabConfirmReason`, `SidebarTab`) + implicit
- **Location**: `crates/m4d-app/src/{main,app,app_shell,tabs,tab_ops}.rs`
- **Representation**:
  - `DesktopApp { state: Option<WindowState>, next_redraw: Option<Instant> }`.
  - `AppUi { tabs: Vec<TabEntry>, active_tab: usize, session: Option<ViewerSession>, renderer: Option<VolumeRenderer>, tab_confirm: Option<TabConfirmModal>, duplicate_notice: Option<DuplicateNotice>, quit_requested: bool, needs_repaint: bool }`.
  - `TabContent`: `Start { open_dataset, import_wizard, settings_open }` | `ActiveDataset { canonical_path, dataset_name, package_id }` | `DormantDataset { canonical_path, parked, sidebar_tab }`.
- **Invariants**:
  - `I19.1`: `!tabs.is_empty()` and `active_tab < tabs.len()`.
  - `I19.2`: `session.is_some() && renderer.is_some()` **iff** `matches!(tabs[active_tab].content, TabContent::ActiveDataset { .. })`; `tabs[active_tab]` is never `DormantDataset`.
  - `I19.3`: At most one tab is `ActiveDataset`, and no two tabs share `canonical_path` or `package_id`.
  - `I19.4`: While `tab_confirm`, `modals.has_blocking_modal()`, or `recoverable_sessions` is active, conflicting viewer/tab/VR/keyboard actions are blocked.
  - `I19.5`: Every scheduled repaint (`motion_3d_until`, `needs_repaint`, VR desktop prefs, async dialog result) wakes the winit event loop promptly.
- **Transition Table (Tabs)**:

| From (`tabs[active_tab]`) | Trigger | Guard | Action | To |
| --- | --- | --- | --- | --- |
| `Start` | `open_package` | Not duplicate | Open `ViewerSession` + `VolumeRenderer`, replace `Start` -> `ActiveDataset` | `ActiveDataset` |
| `ActiveDataset` | `request_switch_tab` / `request_new_tab` / `request_open_in_new_tab` | `!vr && switch_guard == None` | `park_active_tab` (`Active -> Dormant`, `gpu.wait_idle`), activate target (rollback on failure) | `ActiveDataset \| Start` |
| Any | Guarded tab/quit request | `guard == Some(reason)` | Set `tab_confirm = Some(TabConfirmModal { op, reason })` | Same (`tab_confirm=Some`) |
| `tab_confirm=Some` | Confirm button | — | Cancel jobs if `CancelPreprocessing\|CancelFill`, re-check guard for chained confirmation, else execute unchecked op | Target tab / Quit |
| Any | `request_close_tab(idx)` | `!vr && close_guard(idx) == None` | Unload active or `parked.close_clean()`, remove tab; if empty push fresh `Start`; if active closed activate neighbor (or fallback `Start`) | Neighbor / `Start` |

- **Confirmed Bugs**: [B-31](#b-31-repaint-scheduler-drops-motion-settle-clobbers-needs_repaint--freezes-vr-screen), [B-37](#b-37-multi-tab-rollback-blank-screen--unvalidated-session-resume), [B-39](#b-39-blocking-modals-fail-to-isolate-viewer-ui-vr-entry--async-dialog-races).

---

### SM-20: Start / Import Wizard, Async File Dialogs, Modals & Viewport / Focus Input
- **Kind**: Explicit (`StartAction`, `ImportUiAction`, `DialogResult`, `ConfirmAction`, `FocusDrag2d`, `FocusDrag3d`) + implicit
- **Location**: `crates/m4d-app/src/{start_ui,import_state,import_ui,dialogs,modals,app_actions,viewer_ui,viewer_input,focus_ui,focus_3d,widgets}.rs`
- **Representation**:
  - `ImportWizardState`: `Configuring (running=None, pending_warnings=None)` -> `Running (running=Some)` -> (`ReviewWarnings (pending_warnings=Some)` | `Finished (finished_path=Some)` | `Error (error=Some)`).
  - `DialogChannel` + `pending_tiff_export: Option<PendingTiffExport>`.
  - `ModalState { show_controls, show_about, copy_seg, export_tiff, import_from_seg, confirm }`.
  - Viewport interaction: `is_interacting`, `drag_track_override`, `active_seg_stroke_panel`, egui temp states (`focus_drag_2d`, `focus_drag_3d`, `active_handle`).
- **Invariants**:
  - `I20.1`: `ImportWizardState::poll()` handles worker panics (`TryRecvError::Disconnected`); `start()` cannot spawn concurrent workers; `confirm_overwrite` resets whenever destination changes; overwriting an open/parked tab is blocked; `pending_warnings` cannot be silently escaped.
  - `I20.2`: Async `DialogResult`s bind to stable IDs (channel/export context), are ignored/cleared on VR entry or wizard busy state, and clear `pending_tiff_export` on cancel (`None`).
  - `I20.3`: Pointer drag releases always terminate `is_interacting`, `drag_track_override`, and `FocusRoiState::draft_bounds` even when releasing over floating chrome or switching sidebar tabs.
- **Confirmed Bugs**: [B-32](#b-32-floating-chrome-swallows-drag_stopped--permanently-stuck-is_interacting--drag_track_override), [B-38](#b-38-import-wizard-worker-panic-lock-open-tab-overwrite-panic-sticky-overwrite--warnings-escape), [B-39](#b-39-blocking-modals-fail-to-isolate-viewer-ui-vr-entry--async-dialog-races), [B-44](#b-44-focus-roi-draft_bounds-leaks--dual-range-slider-stuck-handle), [B-45](#b-45-api-nanoverflow-guards-and-minor-ui-cleanup-defects).

---

## Part 2: Confirmed Reachable Invalid States & Transitions (Prioritized by Impact)

### Priority P0 — Critical (Data Loss, Memory Corruption / UB, Live VRAM Corruption, Permanent Deadlock / Crash)

#### B-01: Crash recovery silently deletes every track-only crashed session
- **Machine / Invariant**: SM-05 (`I05.2`)
- **Evidence**: `crates/m4d-annotations/src/session.rs:118-131, 166-182` vs `crates/m4d-annotations/src/tracks.rs:82-95`.
- **Reachable Trace**: `find_recoverable` calls `sqlite_has_user_channels(&tr_path)` (`session.rs:121`). `sqlite_has_user_channels` queries `SELECT ... FROM channels` (`session.rs:174, 177, 179`), which exists only in `segmentation.sqlite` — `tracks.sqlite` uses `track_channels` (`tracks.rs:82`). Both queries fail with `no such table: channels`, `.unwrap_or(0) != 0` returns `false`, and when no editable segmentation channel exists `session.rs:130` executes `fs::remove_dir_all(&dir)`.
- **Impact**: **100% permanent data loss** for every track-only crashed session on restart; `RecoverableSession.has_tracks` is always `false`.

#### B-02: Lockfile TOCTOU races, Windows `Drop` lock leak & zombie dir resurrection
- **Machine / Invariant**: SM-05 (`I05.1`)
- **Evidence**: `crates/m4d-annotations/src/session.rs:25-30, 42-61, 71-87, 103-131, 158-164, 170`; `crates/m4d-format/src/os.rs:89-106`.
- **Reachable Traces**:
  1. **Cross-process live session deletion**: `find_recoverable` (`:104-107`) and `discard` (`:84-85`) acquire `session.lock` and immediately `drop(lock)` before inspecting SQLite or calling `fs::remove_dir_all`. If Process A calls `recover(&S)` and opens `segmentation.sqlite` (taking a WAL lock), Process B's `sqlite_has_user_channels` hits `SQLITE_BUSY` (0ms timeout) -> `.unwrap_or(0)` returns `false` -> Process B deletes Process A's active session directory at `:130`.
  2. **Windows clean-exit leak**: Rust drops struct fields *after* `Drop::drop(&mut self)`. `AnnotationSessionDir::_lock: File` (`:28`) stays open and exclusively locked during `fs::remove_dir_all(&self.dir)` (`:161`). On Windows, deleting `session.lock` fails with sharing violation (swallowed by `let _ =`), permanently leaking `<uuid>/session.lock` on every clean close (and `find_recoverable` skips dirs lacking `session.json` at `:109-111`).
  3. **Zombie unrecoverable dir**: If Process B discards `S` before Process A calls `recover(&S)`, `open_exclusive_lock` (`os.rs:93, 98`) recreates the directory and `session.lock` without `session.json`, returning `Ok` for an empty session that can never be recovered on crash.
  4. `create_new` (`:43-46`) races with concurrent `find_recoverable` between `create_dir_all` and `open_exclusive_lock`, leaks `dir` if `session.json` write fails (`:60`), and maps all I/O errors (`ENOSPC`/`EACCES`) to `SessionLocked`.

#### B-03: Recovered unsaved sessions have empty `dirty_channels` -> silently deleted on close
- **Machine / Invariant**: SM-05 (`I05.3`)
- **Evidence**: `crates/m4d-annotations/src/labels.rs:115`, `crates/m4d-annotations/src/tracks.rs:123`, `crates/m4d-viewer/src/annotations.rs:209-261, 273-276`.
- **Reachable Trace**: User clicks `"Recover Latest"` -> `recover_session(0)` -> `open_stores(dir, false)`. `SegmentationStore::open` and `TracksStore::open` initialize `dirty_channels = HashSet::new()`. Closing the tab or quitting without a new edit sees `has_unsaved_changes() == false`, skips confirmation, and runs `mark_clean_close()` -> `remove_dir_all`, permanently deleting the recovered unsaved annotations.

#### B-04: Failed recovery or init silently bricks annotations
- **Machine / Invariant**: SM-05 (`I05.4`)
- **Evidence**: `crates/m4d-viewer/src/annotations.rs:190-192, 209-224`, `crates/m4d-app/src/app.rs:466-475`.
- **Reachable Trace**: `recover_session` clears `self.recoverable` at `:214` *before* `open_stores(dir, false)` (`:215`). `app.rs:467/471` ignores `Result` with `let _ = ...`. If `open_stores` or `start_fresh` fails (corrupt SQLite / disk error), `recoverable` is now empty so the recovery modal vanishes while `seg = None, tracks = None, session_dir = None` permanently (and `for_manifest:191` similarly swallows `start_fresh()` errors).

#### B-05: GPU atlas pinned-slot oversubscription -> live VRAM corruption & livelock
- **Machine / Invariant**: SM-12 (`I12.1`), SM-08 (`I08.2`)
- **Evidence**: `crates/m4d-viewer/src/residency_gpu.rs:94-130, 297-370`, `crates/m4d-viewer/src/residency.rs:202-206, 244-255, 320-354, 380-405`, `crates/m4d-render/src/atlas.rs:275-286, 424-471, 536-565`.
- **Reachable Traces**:
  1. **Playback `Preparing` deadlock & VRAM corruption**: Stopped at `t=0, lod=0` (`pub_non_const = 60`, `atlas_capacity = 100`). User hits Play (`lod=1`, 20 slots/frame, `horizon = [t1, t2, t3]`). `compute_gpu_horizon_count` (`residency_gpu.rs:341-370`) ignores `pub_non_const` and computes `gpu_horizon_count = 3`. `update_gpu_pins` (`:94-130`) pins `pub(60) + cur(20) + t1(20) = 100` and breaks before pinning `t2`/`t3`. `stage_and_publish` (`residency.rs:346-354`) uploads all `horizon[..3]` anyway -> `t2` evicts 20 **pinned** bricks from `published` & `current` via `acquire_slot` fallback (`atlas.rs:556-565`). `resolve_presentation` fails to commit `current`; `published` stays live pointing to overwritten VRAM slots; `atlas_state` is unchanged so `detect_stale_atlas` never runs; repeats forever.
  2. **Static tail warming livelock**: `compute_fittable_tail_count` (`residency_gpu.rs:297-339`) also ignores `pub_non_const`. Uploading unpinned tail bricks at `residency.rs:338-344` evicts `published` & `current` before `resolve_presentation` (`:380`), while passing stale `target_gpu_ready = true` to `build_report` (`:397`).
  3. **Silent `MaskPool` pinned eviction**: When `MaskPool` hits `max_slots` (`mask_pool.rs:62-64`), `evict_masked_brick` (`atlas.rs:438-467`) falls back to evicting a pinned masked brick without bumping `atlas.generation()`, so `detect_stale_atlas` never runs while shaders sample the new brick's voxels/mask at the old brick's page-table slot.

#### B-06: `BrickCache` permanent `in_flight` leak & decode/playback deadlock on I/O error
- **Machine / Invariant**: SM-11 (`I11.1`)
- **Evidence**: `crates/m4d-viewer/src/brick_cache.rs:72-74, 106-124, 154-196`; `crates/m4d-viewer/src/residency.rs:116-118`; `session.rs:741`.
- **Reachable Trace**: `submit_keys` inserts `K` into `self.in_flight` (`:191`). If worker hits `Err` on `lookup_brick` (`:72`) or `Err`/`Ok(None)` on `read_brick_raw_bytes` (`:106` — e.g. CRC failure or transient network FS error), the worker sends nothing on `tx`. `drain_decoded` never removes `K` from `in_flight`.
- **Impact**: `K` can never be retried, `has_pending_work()` stays `true` forever (100% repaint spinloop), playback hangs in `Preparing`/`Delayed`, and 1024 failed bricks permanently hit the `in_flight.len() < 1024` cap, deadlocking all future decoding.

#### B-07: `FrameBrickPlan::signature_hash` omits interior slice bricks -> permanent black holes
- **Machine / Invariant**: SM-12 (`I12.2`)
- **Evidence**: `crates/m4d-viewer/src/compile.rs:212-234`, `crates/m4d-viewer/src/residency.rs:207-226, 240-261`.
- **Reachable Trace**: `signature_hash()` hashes only `bricks.len()`, `bricks.first()`, and `bricks.last()` (`compile.rs:225-227`). Rotating or panning an oblique slice such that the endpoints and count stay equal while middle intersected bricks change produces an identical `plan_sig`. `stage_and_publish` hits `last_settled` (`residency.rs:210-226`) and skips submitting/uploading the newly intersected interior bricks.
- **Impact**: Permanent missing black brick holes in 2D slices with `missing_active == 0` and `needs_repaint == false`.

#### B-09: `LanServer` TOCTOU race blackholes streaming on takeover & duplicate `PairRequest` self-destruct
- **Machine / Invariant**: SM-16 (`I16.1`)
- **Evidence**: `crates/m4d-vr/src/lan/server.rs:390-471`.
- **Reachable Traces**:
  1. **Takeover blackhole**: Thread B replaces `active_ws` and sets `stop_A = true` (`:402-406`) *before* incrementing `active_gen` (`:408`). Thread A wakes, checks `active_gen == 1` (`:460`, true!), preempts before `outbound_slot.lock()` (`:461`). Thread B sets `active_gen = 2` and `outbound_slot = Some(out_tx_B)` (`:420-422`). Thread A resumes and executes `*g = None` (`:463`), permanently wiping Client B's outbound channel. Same TOCTOU on concurrent `PairRequest`s and quick reconnects.
  2. **Duplicate `PairRequest` self-destruct**: An already-paired WS sending `PairRequest` with the valid PIN replaces `active_ws` with its own `session_stop` (`:404`) and calls `prev_stop.store(true)` (`:406`), terminating itself immediately after reporting `PairResponse { accepted: true }`.

#### B-10: Unfiltered VR generations tear down new sessions & emit cross-generation packets
- **Machine / Invariant**: SM-16 (`I16.2`), SM-17 (`I17.1`)
- **Evidence**: `crates/m4d-vr/src/backend.rs:84-86, 111-150, 197, 211`; `crates/m4d-vr/src/lib.rs:260-325, 467, 627`.
- **Reachable Traces**:
  1. On takeover (`Client 1 -> Client 2`), Thread 1 exits up to 2ms+ after `ClientPaired(2)` and sends `ClientDisconnected(1)`. `LanVrBackend::poll` forwards `ClientDisconnected`, `PoseInput`, and `SessionEvent` without checking `generation == self.pipeline.generation()`. `VrController` (`lib.rs:269-275`) ignores `generation`, resetting live Client 2 back to `Pairing`, wiping `latest_pose` and `passthrough_active`, and canceling authoring.
  2. `LanVrBackend::active_generation()` reads `server.active_generation()` (updated on the WS thread) while `CreditPipeline` tracks the last polled generation. A takeover between `poll()` and `send_stereo_frame()` tags a gen-1 delta frame (with gen-1 `frame_seq`) as `generation = 2`.
  3. `VrBackendEvent::Paired` (`lib.rs:260-268`) does not clear `latest_pose` or `passthrough_active`, so `lib.rs:325` immediately renders and streams Client 1's poses to Client 2 before Client 2 enters XR.

#### B-11: VR flow control — dropped frame corrupts DPB, menu credit leak & 1.5s VR↔AR switch freeze
- **Machine / Invariant**: SM-16 (`I16.3`), SM-17
- **Evidence**: `crates/m4d-vr/src/lan/server.rs:371`, `crates/m4d-vr/src/lib.rs:284-317, 393-405, 466-476, 537, 642-646`, `crates/m4d-vr/src/menu/mod.rs:375-385`, `crates/m4d-vr/src/lan/pipeline.rs:76-94, 144-148`.
- **Reachable Traces**:
  1. **DPB corruption**: `out_tx` (cap 8) is filled by unconditional `send_overlay` calls (`lib.rs:476`). `take_pending_idr()` (`:537`) consumes `pending_idr`, `render_and_encode` advances the HW encoder DPB, and `send_stereo_frame` (`:642`) returns `false`. Line 643 releases `frame_seq` **without** calling `request_idr()`/`stereo.force_idr()`, causing subsequent P-frames to reference a never-sent frame.
  2. **Menu credit leak + lost update**: `menu.step_and_render` sets `dirty = false` and `last_hash = hash` (`menu/mod.rs:375, 381`); `lib.rs:403` ignores `send_menu_texture`'s `bool` return. On full `out_tx`, the 1-frame menu credit deadlocks for 1500ms (freezing all VR menu input via `can_send_menu`), and the dropped menu frame is never retransmitted because `dirty == false` and `last_hash == hash`.
  3. **1.5s freeze on VR↔AR switch**: `SessionEvent(1/2)` (`lib.rs:285-300`) never clears `CreditPipeline::in_flight_frames` or `in_flight_menu`. When the headset restarts WebXR with 2 stereo frames + 1 menu in flight (discarded by `resetDecoder()`), host stays at 0 credits for 1500ms until watchdog recovery.

#### B-12: `VrController::stop()` drops `CTRL_DISCONNECT` & JS `ws.onclose` traps headset in XR
- **Machine / Invariant**: SM-16 (`I16.4`), SM-18
- **Evidence**: `crates/m4d-vr/src/lib.rs:209-213`, `crates/m4d-vr/src/lan/server.rs:205-215, 373-385`, `crates/m4d-vr/receiver/app.js:63-66, 82`.
- **Reachable Trace**: `VrController::stop()` queues `CTRL_DISCONNECT` into `out_tx` and immediately drops `LanServer` -> `shutdown = true`. The WS loop (`server.rs:373`) exits before draining `out_rx`, so `CTRL_DISCONNECT` is never transmitted. The headset sees `ws.onclose` (`app.js:63-66`), which never calls `xrSession.end()`, trapping the user in a frozen WebXR session.

#### B-13: JS receiver stale seq ACKs on reconnect & out-of-order frame regression
- **Machine / Invariant**: SM-18 (`I18.2`), SM-16 (`I16.3`)
- **Evidence**: `crates/m4d-vr/receiver/app.js:19-20, 25-39, 53-85, 140-162, 196-199`, `crates/m4d-vr/receiver/decode.js:176-207`, `crates/m4d-vr/src/lan/pipeline.rs:107-123`.
- **Reachable Traces**:
  1. Reconnecting to generation 2 on the same page leaves `shownFrameSeq` / `shownMenuSeq` / `shownTimepoint` / `shownPlacementSeq` / `ackDirty` from gen 1 (e.g. `shownFrameSeq = 1200`). When gen-2 menu 1 finishes first, `onXrFrame` sends `FrameAck(gen=2, frame_seq=1200, shownT=old, shownPlace=old, menu_seq=1)`. Host `on_ack` pops gen-2's unshown frames (`1 <= 1200`) and unlocks the VR authoring admission gate with stale `shown_timepoint`/`shown_placement_seq`.
  2. When switching codecs (Zstd->H264) or passthrough (AR->VR), a faster newer frame 11 completes before slower frame 10 in `zstd-worker`. `tryEmit(10)` lacks a `seq > shownFrameSeq` guard -> overwrites the displayed frame with frame 10 and regresses `shown_timepoint`/`shown_placement_seq` on both receiver and host (`pipeline.rs:116-117`).

#### B-14: JS `FramePipelineDecoder` watchdog loop, unbounded `alphaBySeq` leak & stale decoder callbacks
- **Machine / Invariant**: SM-18 (`I18.3`, `I18.4`)
- **Evidence**: `crates/m4d-vr/receiver/decode.js:164-187, 209-312`.
- **Reachable Traces**:
  1. **Watchdog loop**: `resetDecoder()` (`:258-266`) does not reset `lastSubmitMs`. When an in-flight delta arrives before the IDR, `submitStereo` calls `ensureVideoDecoder` (`:299`, creating non-null `this.decoder`) *before* dropping the delta (`:301-304`). Next `onXrFrame` (~11ms later), `checkWatchdog()` (`:269`) sees `this.decoder && oldLastSubmit > lastOutput && elapsed > 1200` and immediately kills the new decoder again in an infinite loop.
  2. **Unbounded `alphaBySeq` leak & cross-generation collision**: `submitStereo` posts `alphaPayload` to `zstd-worker` (`:287-292`) *before* dropping non-keyframes (`:301-304`). When the worker replies (`:182`), `alphaBySeq.set(m.seq, ...)` inserts an orphaned ~2 MB buffer because `ring` no longer has `m.seq` (no cap anywhere -> OOM). `resetDecoder()` never clears `ring` or `alphaBySeq`, so on reconnect (`frameSeq` resets to 1), gen-2 frame 1 pairs with stale gen-1 alpha.
  3. Stale `VideoDecoder` async `error`/`output` callbacks lack `this.decoder === dec` checks (can kill replacement decoder); `configure`/`decode` lack `try/catch`; switching to `CODEC_ZSTD_RGBA8` never closes `this.decoder`.

#### B-15: JS `zstd-worker.js` poisoned `wasmPromise`, leaked WASM allocs & swallowed errors
- **Machine / Invariant**: SM-18 (`I18.4`)
- **Evidence**: `crates/m4d-vr/receiver/zstd-worker.js:1-41`, `crates/m4d-vr/receiver/decode.js:173-187`.
- **Reachable Trace**: `ensureWasm()` caches `wasmPromise` without checking `r.ok` or resetting on rejection -> a single transient fetch error permanently breaks menu textures, lossless Zstd frames, and AR alpha for the page lifetime. `dealloc` is not in `finally` (leaks 16–32 MB on trap), `written === expectedLen` is unchecked (`GL_INVALID_OPERATION` on short output), and `decode.js:175` ignores `m.error` without calling `dropSeq(m.seq)`.

#### B-17: `SegmentationStore` LRU permanently pins first 256 chunks -> 0% hit rate
- **Machine / Invariant**: SM-06 (`I06.1`)
- **Evidence**: `crates/m4d-annotations/src/label_chunks.rs:39-44, 414-427`, `crates/m4d-annotations/src/labels.rs:112`.
- **Reachable Trace**: `read_chunk` cache hit (`label_chunks.rs:40-44`) increments `self.tick` and updates `entry.tick` **without pushing `(key, self.tick)` to `self.lru`**. Once 256 chunks are read twice (e.g., during `export_labels_tiff_16bit`, which reads each chunk 64 times across `z = 0..64`), `insert_cache` for chunk #257 drains all 256 stale `(K_i, old_tick)` entries from `lru` (all skipped because `e.tick != t`) and then **evicts chunk #257 itself**.
- **Impact**: 128 MiB permanently pinned, 0% hit rate for chunks #257+ (up to 64× export slowdown), and `peek_cached_voxel` permanently returns `0` for chunks #257+. Also `lru` grows unboundedly when `cache.len() <= 256`.

#### B-18: `TracksStore::import_sqlite` destroys all points on Undo+Redo and drops `parent_id`; non-atomic CSV/seg imports
- **Machine / Invariant**: SM-07 (`I07.2`)
- **Evidence**: `crates/m4d-annotations/src/tracks_io.rs:51-90, 100-106, 142-145`; `crates/m4d-annotations/src/tracks_csv.rs:8-86, 88-139`; `crates/m4d-annotations/src/seg_to_tracks.rs:12-106`.
- **Reachable Traces**:
  1. `import_sqlite` calls `self.create_track(ch.id, Some(&st.name), None)` (`tracks_io.rs:53`) — dropping all `parent_id` lineage AND pushing `TrackUndoOp::CreateTrack(default_tr)` onto `self.undo` (wiping prior user undo/redo). Points are bulk-inserted without undo ops (`:79-88`). Pressing Undo deletes the track and all its points (`:100-105`); pressing Redo re-inserts only the empty track row with stale metadata and **zero points** (`:142-144`).
  2. `import_tracks_csv` (`:61-63`) resolves `parent_id` single-pass — dropping forward-referenced parents even on round-trip from `export_tracks_csv` (which orders by `track_id` and omits 0-point tracks), overcounts duplicate `(track_id, t)` rows, and both `import_tracks_csv` and `convert_segmentation_to_tracks` commit non-atomically while flooding/wiping `self.undo`.

#### B-19: Unpurged Undo/Redo after delete/clear + ID reuse causes cross-channel corruption & SQLite crashes
- **Machine / Invariant**: SM-06 (`I06.3`), SM-07 (`I07.1`, `I07.3`)
- **Evidence**: `crates/m4d-annotations/src/labels.rs:168-172, 214-229, 384-393, 500-529, 554-568`; `crates/m4d-annotations/src/tracks.rs:156-160, 213-245, 271-433`.
- **Reachable Traces**:
  1. `delete_channel(0)` / `clear_all_labels` / `delete_label` (`labels.rs`) and `delete_channel(0)` / `clear_all_tracks` (`tracks.rs`) do not purge `self.undo`/`self.redo`. Both stores allocate new channel/track/label IDs via `MAX(id) + 1` (reusing deleted max IDs).
  2. Deleting channel 0 -> creating a new channel (reuses `id = 0`) -> pressing Undo overwrites the brand-new channel with deleted chunks/tracks, or fails with `UNIQUE constraint failed: tracks.id` (`tracks_io.rs:143`).
  3. `delete_label` removes the `labels` row outside undo while pushing a voxel undo step -> Undo resurrects invisible ghost voxels whose ID collides with the next `allocate_label`.
  4. `TracksStore::set_point` (`tracks.rs:376-401`) inserts orphan points for non-existent `track_id`; `delete_point` (`:409` vs `:419`) dirties clean channels on no-op; `delete_track` leaves dangling `parent_id` on children; `update_track_metadata` allows cycles and cross-channel parents.

#### B-20: Non-atomic multi-transaction edits & pop-before-commit Undo/Redo
- **Machine / Invariant**: SM-06 (`I06.2`), SM-07 (`I07.3`)
- **Evidence**: `crates/m4d-annotations/src/label_chunks.rs:141-234, 318-401`; `crates/m4d-annotations/src/tracks_io.rs:95-170`; `crates/m4d-annotations/src/labels.rs:231-353`.
- **Reachable Traces**:
  1. `apply_l0_edits` commits L0 (`:173`) separately from each coarse LOD transaction (`:388-392`) -> crash or `SQLITE_FULL` leaves permanent `L0 != L1 != L2` desync.
  2. `SegmentationStore::undo`/`redo` pop `self.undo`/`redo` (`:189, 213`) and insert `dirty_channels` (`:171, 197, 221`) *before* `tx.commit()` and `decode_label_chunk`; `TracksStore::undo`/`redo` pop before executing multi-statement SQL with **no transaction at all** -> any error permanently drops the op and leaves half-applied DB state.
  3. `SegmentationStore::copy_channel` and `import_sqlite` create the channel before starting a transaction and do not validate imported label IDs (`0` or `> 65535` truncates via `as u16`) or chunk payload lengths.

#### B-21: `VideoToolboxEncoder` aliasing UB, async callback race/UAF & silent corrupt packets
- **Machine / Invariant**: SM-10 (`I10.2`, `I10.3`)
- **Evidence**: `crates/m4d-video-enc/src/videotoolbox.rs:381-509, 515-620, 657-746`.
- **Reachable Traces**:
  1. `sink_ptr` is derived from `Box<CallbackSink>` (`:547`), moved into `Self` (`:602`), and mutated via `&mut self.sink` while `vt_output_callback` dereferences `sink_ptr` as `&mut CallbackSink` (`:396`) on VideoToolbox's background thread without a mutex -> Rust `Box` aliasing UB and data race.
  2. `Drop` (`:611-620`) calls `vt_invalidate` + `cf_release` without draining via `vt_complete_frames`, risking callback UAF against freed `Box<CallbackSink>`/`Box<VtFns>`.
  3. On `cm_get_data`/`cm_block_ptr`/`cm_block_copy` failure (`:462-482`), callback returns early *without* setting `sink.error` after writing SPS/PPS -> `encode_nv12` returns `Ok` with parameter-set-only corrupt packet and clears `pending_idr`. `CVPixelBufferLockBaseAddress` status and null plane pointers are unchecked (`:658`).

#### B-22: `MediaFoundationEncoder` COM leaks & keyframe corruption on `NEED_MORE_INPUT`
- **Machine / Invariant**: SM-10 (`I10.1`, `I10.2`, `I10.3`)
- **Evidence**: `crates/m4d-video-enc/src/mediafoundation.rs:404-438, 525-534, 582, 632-743`.
- **Reachable Traces**:
  1. `MFCreateMediaType` error (`:435`) returns directly from `new()`, bypassing cleanup (`:525-534`) and leaking `IMFTransform` + `MFStartup` refcount.
  2. Frame 0 (`is_idr = true`): HW MFT returns `MF_E_TRANSFORM_NEED_MORE_INPUT` (`:724`) -> treated as `Ok` with `data = []`, clears `self.pending_idr = false` (`:734`), increments `frame_index`, returns 0-byte "keyframe"; Frame 1 emits Frame 0's real IDR tagged `is_keyframe: false`.
  3. When `!provides_samples`, if `ProcessOutput` nulls `odb.sample` on error/`NEED_MORE_INPUT`, allocated `out_sample` is leaked (`:671-689, 723`). Unchecked `Lock` (`:633`) and unhandled `MF_E_TRANSFORM_STREAM_CHANGE` / `MF_E_NOTACCEPTING`.

#### B-23: `VaApiEncoder` H.264 POC wrap corruption, `VaBuffer` leaks & unclosed `vaBeginPicture`
- **Machine / Invariant**: SM-10 (`I10.2`, `I10.3`)
- **Evidence**: `crates/m4d-video-enc/src/vaapi.rs:256-258, 627-660, 706-879`.
- **Reachable Traces**:
  1. `poc = (c_int::from(frame_num % 8)) * 2` (`:707`) writes `top/bottom_field_order_cnt = 0` on frame 8 while `prev_poc = 14`, corrupting VA-API H.264 DPB ordering every 8 frames (only `pic_order_cnt_lsb` should wrap mod 16).
  2. Any `?` in buffer setup (`:728-799`, including `push_packed_header:652`) exits before `destroy_buffer` (`:864-866`), permanently leaking VA buffers.
  3. `vaRenderPicture` error (`:818`) returns without calling `vaEndPicture`, wedging `context_id` in open picture state. Post-`vaEndPicture` failure (`:831-845`) leaves `ref_slot`/`gop_frame_num`/`pending_idr` desynced from HW.

#### B-24: `NvencEncoder` lost IDR, zombie `reconfigure` state & null-slice UB
- **Machine / Invariant**: SM-10 (`I10.1`, `I10.2`)
- **Evidence**: `crates/m4d-video-enc/src/nvenc.rs:235, 381-440, 450-479`.
- **Reachable Traces**: `pending_idr = false` (`:382`) runs before `nvEncEncodePicture` / `nvEncLockBitstream` (lost IDR on failure); in `reconfigure` (`:460-476`), `allocate_buffers` destroys old buffers first and on failure leaves `input_buf = null, bitstream_buf = null` with HW already reconfigured; `:437` calls `slice::from_raw_parts` without checking `!bitstreamBufferPtr.is_null()`; `:456` opens a second NVENC session before dropping `*self`.

#### B-25: `PackageWriter::finish` destructive overwrite, missing fsyncs & shard rotation corruption
- **Machine / Invariant**: SM-01 (`I01.1`–`I01.4`)
- **Evidence**: `crates/m4d-format/src/package.rs:335-412, 475-535`; `crates/m4d-packaging/src/pipeline.rs:164-169`.
- **Reachable Traces**:
  1. `finish(overwrite=true)` runs `fs::remove_dir_all(&self.destination)` (`:519`) *before* `fs::rename(&self.temp_dir, &self.destination)` (`:522`). If `rename` fails or power is lost, both old and new packages (`Drop` deletes `temp_dir`) are permanently destroyed.
  2. With `overwrite=false`, Unix `fs::rename` silently overwrites an empty existing directory; shard files are only `flush()`ed (never `sync_all()`ed) and neither `shards/` nor destination parent is fsynced.
  3. `start_new_shard` (`:336-342`) calls `current_shard_writer.take()` before `flush()?` and `current_shard_id += 1` -> on flush failure + retry, `File::create` truncates and destroys the live committed shard! `append_shard_bytes` partial write leaves `current_shard_offset` desynced; `write_encoded_brick` appends bytes before validating `key` / indexing `levels[lod]` and `recs[idx]`.

#### B-26: Packaging timepoint validation panic, source parser panics & calibration mismatch
- **Machine / Invariant**: SM-03 (`I03.1`–`I03.3`)
- **Evidence**: `crates/m4d-packaging/src/pipeline.rs:206, 218-227, 391-394, 435-478, 584-636`; `tiff_source.rs:277-298, 335, 512-525`; `mrc_source.rs:143-152, 230-235, 302-318`; `background_flood.rs:220-464`; `hierarchy.rs:356-442`.
- **Reachable Traces**:
  1. **Guaranteed mid-packaging panic**: Row 0 (`T = 1` intensity) sets `timepoint_count = 1`; Row 1 (`T = 5` intensity) sees `timepoint_count == 1` (`pipeline.rs:219`) and silently overwrites `timepoint_count = 5`. At `t = 1` (`:435`), reading Row 0 panics out-of-bounds (`tiff_source.rs:335` / `mrc_source.rs:303`).
  2. **ImageJ zero-dim panic & OOB IFD**: `tiff_source.rs:518-525` omits `.max(1)` on fallback `channels`/`slices` -> `hierarchy.rs:377` underflows `nz - 1`; multi-file TIFF (`:277-298`) emits `ifd >= pages_first` when `channels > pages_first`.
  3. `mrc_source.rs:143-152` unchecked `u64` multiplications overflow on crafted headers; multi-file 4D MRC drops `t >= 1`; `pipeline.rs:391-394` writes `[source_min, source_max]` instead of `[quant_min, quant_max]` on identity calibration; `cancel` is unchecked inside flood-fill, dilation, L0 encode, and per-Z seg packaging.

#### B-27: `IndexReader` panics on malformed section geometry & skips lazy section CRCs
- **Machine / Invariant**: SM-02 (`I02.1`, `I02.2`)
- **Evidence**: `crates/m4d-format/src/index.rs:280-325, 370-437`.
- **Reachable Trace**: `IndexReader::open` never verifies `u64::from(gx) * u64::from(gy) * u64::from(gz) == brick_count` (or non-zero dims / duplicate section keys). `lookup()` bounds-checks only `bx < gx, by < gy, bz < gz`, then panics with slice OOB (eager `:403`) or u64 underflow (`section.brick_count - first_rec`, lazy `:425`). In lazy mode (`body_len > 64 MiB`), `section_crc32c` is never verified anywhere.

---

### Priority P1 — High (Broken Core Workflows, Silent Data Corruption, UI Freeze / Blank Screen, Unusable Modes)

#### B-08: Residency RAM budget eviction, atlas shrink, OOM thrash & slice fallback bugs
- **Machine / Invariant**: SM-11 (`I11.2`), SM-12 (`I12.3`, `I12.4`)
- **Evidence**: `crates/m4d-viewer/src/brick_cache.rs:144-147, 229-252`, `crates/m4d-viewer/src/residency.rs:108-110, 210-226, 240`, `crates/m4d-viewer/src/residency_gpu.rs:155-161, 248-250, 478-491`.
- **Reachable Traces**:
  1. `resize_ram_budget` passes `&HashSet::new()` to `evict_ram_to_budget` and does not clear `last_settled` -> evicts currently displayed bricks from RAM (breaking `sample_cached_voxel` picking & subsequent GPU readiness checks).
  2. Shrinking `atlas_capacity` (`atlas.rs:484-489, 530-532`) is omitted from `last_pin_key`, keeping oversized `cached_gpu_horizon_count`/`cached_fittable_tail`.
  3. Single-frame oversubscription (`target_non_const > atlas_capacity`) or `upload_brick` OOM retries infinitely at 100% GPU load; Branch 3 hard swap (`residency_gpu.rs:155-161`) clears GPU page table to `&[]` before multi-frame budgeted uploads finish (black flashes).
  4. Slice fallback to `prev` (`residency_gpu.rs:478-491`) checks `p.slice_lods[idx] > plan.slice_lods[idx]` without verifying spatial coverage -> black slice regions when zooming + scrolling or switching desktop↔VR slice.

#### B-16: JS receiver duplicate WS race, zombie `XRSession` leak & disposed GL mesh load
- **Machine / Invariant**: SM-18 (`I18.1`)
- **Evidence**: `crates/m4d-vr/receiver/app.js:53-85, 140-169, 202-205`; `crates/m4d-vr/receiver/gl.js:191-230`.
- **Reachable Traces**: Clicking "Pair" twice orphans `ws1` without closing it; when `ws1.onclose` fires it zeroes `generation` and disables VR/AR buttons for live `ws2`. `ws.onmessage` never checks `msg.generation === generation`. `startXrSession` assigns `xrSession = session` before `makeXRCompatible()` / `requestReferenceSpace("local-floor")` (no `"local"` fallback, no re-entrancy guard) -> failure leaks a live black WebXR session with no `onend` handler. `!pose` early return (`app.js:168`) skips watchdog & ACK flush. `gl.js` `loadControllerMeshes()` can allocate GL buffers after `dispose()`.

#### B-28: Async fill & active brush stroke races, LOD 2+ preview corruption & mid-stroke wipe
- **Machine / Invariant**: SM-14 (`I14.2`, `I14.3`)
- **Evidence**: `crates/m4d-viewer/src/annotations_edit.rs:52-123, 253-342`, `annotations.rs:534-613`, `annotations_gpu.rs:156-262`, `crates/m4d-annotations/src/label_chunks.rs:236-316`, `crates/m4d-app/src/{app_actions.rs:326-380, seg_ui.rs:60-149, viewer_ui.rs:124-132}`.
- **Reachable Traces**:
  1. `delete_seg_channel`, `delete_label`, `clear_all_labels`, `begin_seg_stroke`, and `Drop` never cancel `pending_fill`: completing fill writes zombie chunks to deleted/reused channels, ghost voxels for deleted labels, or gets silently overwritten when an overlapping active brush stroke commits; `cancel_pending_fill` detaches worker threads holding `Arc<PackageReader>` + up to 280 MB RAM.
  2. When `sync_labels_to_gpu` triggers `full_sync_needed` mid-stroke (e.g. LOD change as stroke grows), `label_atlas.clear(gpu)` reloads only SQLite and uploads only the latest `pending_gpu`, erasing all earlier `stroke.touched_l0` preview chunks until mouse release.
  3. `compute_coarse_preview` (`label_chunks.rs:236-316`) only builds LOD 1 for current-move `l0_dirty`, so at LOD 2+ sibling LOD 1 chunks fall back to stale pre-stroke SQLite data, erasing earlier moves of the same stroke from LOD 2+ preview.
  4. `Ctrl+Z`, `ArrowLeft`/`ArrowRight`, and playback advance are unguarded during active strokes (`Ctrl` is already held while painting!), corrupting undo or painting invisibly on stale `t`.

#### B-29: `MorphOp::Close` destroys adjacent labels, unflushed TIFF export & non-atomic save paths
- **Machine / Invariant**: SM-06 (`I06.5`), SM-07
- **Evidence**: `crates/m4d-annotations/src/morphology.rs:73-83, 381`, `export_tiff.rs:16-122`, `labels.rs:68-70, 570-581`, `tracks.rs:74-76, 499-510`, `tracks_csv.rs:93-94`, `fill.rs:348`, `fill_erase.rs:51-59`.
- **Reachable Traces**:
  1. `MorphOp::Close` with `overwrite_others = true` dilates target label over neighbor Label 2, then `run_erode` writes `0` (`morphology.rs:381`) instead of restoring Label 2 from `base_chunks`.
  2. `export_labels_tiff_16bit` and `Slices2D` drop `BufWriter` without flushing -> swallows `ENOSPC`/`EIO` and renames truncated file onto destination; `Slices2D` writes directly without temp files; unsanitized `base_name` (`dataset_name`) enables path traversal or `ENOENT`.
  3. All 6 open/save/export functions fail on bare relative paths (`Path::new("x.sqlite").parent() == Some("")` -> `create_dir_all("")` fails `ENOENT`); `save_atomic` uses `fs::rename` (fails overwriting existing files on Windows), leaks `.tmp` if `VACUUM INTO` fails, and breaks on non-UTF-8 paths via `to_string_lossy()`.
  4. `fill.rs:348` checks `(voxel_count & 65535) == 0` while adding up to 6 voxels/iter (skipping cancel/progress checks); `find_connected_region` ignores `only_unlabeled`/locked labels during BFS so fill tunnels through closed locked-label walls.

#### B-30: Unenforced `read_only`, desynced channel selection & broken LOD >= 1 label picking
- **Machine / Invariant**: SM-06 (`I06.4`), SM-14 (`I14.4`)
- **Evidence**: `crates/m4d-annotations/src/labels.rs:163-568`, `crates/m4d-viewer/src/{annotations.rs:534-680, annotations_edit.rs:52-172, annotations_gpu.rs:64-113}`, `crates/m4d-app/src/{viewer_bar.rs:526-615, seg_ui.rs:23-63,125-171,226-280, tracks_ui.rs:28-67, vr_ui.rs:289-352}`.
- **Reachable Traces**:
  1. `SegmentationStore` never checks `read_only`: toggling label visibility/lock/color on a packaged read-only segmentation mutates SQLite and marks it dirty (triggering `"Discard unsaved changes?"`); `Ctrl+Z` ignores both `read_only` and `locked` labels.
  2. Switching or creating a Tracks channel (`viewer_bar.rs:559, 606`) never updates `active_track_id` -> `Ctrl+Left` Place/Edit/Erase silently edits a track in the **previous** channel! Deleting a seg or track channel (`seg_ui.rs:60`, `tracks_ui.rs:64`) leaves `ViewerState::selection` holding the deleted channel ID (breaking `PageUp`/`PageDown` and creating zombie tracks under deleted IDs); `delete_seg_channel` / deleting last label / `clear_all_labels` leaves stale `active_label_id` -> painting writes ghost voxels. VR copy-seg (`vr_ui.rs:297, 331`) never updates `selection`.
  3. `sample_visible_label_cached` -> `peek_cached_voxel` only checks L0 chunks in the 256-chunk LRU, returning `0` whenever labels are rendered at LOD >= 1 (breaking 3D `EraseBrush`/`EraseFill`/`PickLabel`/`ExpandShrink` and hover readouts). `sync_labels_to_gpu` doesn't check `label_atlas.generation()` or return `true` on display-flag changes.

#### B-31: Repaint scheduler drops motion settle, clobbers `needs_repaint` & freezes VR screen
- **Machine / Invariant**: SM-15 (`I15.3`), SM-19 (`I19.5`)
- **Evidence**: `crates/m4d-app/src/main.rs:124-129, 299-305`, `crates/m4d-app/src/app.rs:186, 235-256, 410-420, 617, 696-705`, `crates/m4d-app/src/dialogs.rs:78-214`, `crates/m4d-viewer/src/session.rs:281, 740-746`.
- **Reachable Traces**:
  1. Scrolling wheel once in 3D sets `motion_3d_until = Instant::now() + 80ms`. `app.rs:697` calls `ctx.request_repaint_after(rem)`, which `main.rs` ignores; `next_repaint_wait` (`app.rs:235-256`) and `FrameReport.needs_repaint` (`session.rs:740-746`) omit `motion_3d_until` -> `ControlFlow::Wait` parks permanently at blurry 75% 3D resolution.
  2. Clicking `"Enter VR"` (or `File -> Close/New/Quit` triggering `tab_confirm`, `ToggleTheme`, `SelectDynamicTab`) sets `self.needs_repaint = true` inside `apply_ui_actions` (`app.rs:617`), which `app.rs:700` immediately **overwrites** with `false`. Next `about_to_wait` (`main.rs:299-305`) returns early on `is_vr_active()` when `tick_vr()` returns `false` -> window freezes showing the desktop viewer instead of the VR QR/PIN screen (and VR desktop pref buttons appear dead until mouse move).
  3. `NativeDialogProvider` threads never wake winit when a dialog closes, stalling `poll_dialogs()` in `ControlFlow::Wait`.

#### B-32: Floating chrome swallows `drag_stopped` -> permanently stuck `is_interacting` & `drag_track_override`
- **Machine / Invariant**: SM-20 (`I20.3`)
- **Evidence**: `crates/m4d-app/src/viewer_ui.rs:185, 212-214, 275-420`, `crates/m4d-app/src/viewer_input.rs:225-251, 257-299`, `crates/m4d-app/src/app.rs:223-233`.
- **Reachable Traces**:
  1. Start orbiting 3D (`is_interacting = true`) and release primary mouse button over `"Sections"` pill or Maximize/Flip buttons -> `overlay_consumed = true` skips `handle_panel_input`, missing `resp.drag_stopped()`. `is_interacting` stays permanently `true` (75% blurry 3D, deferred tail LODs, 2ms upload budget).
  2. Same release over chrome during `TrackTool::Edit` drag strands `drag_track_override = Some(...)` forever; stepping timepoint mid-drag writes to the wrong `t` because `drag_track_override` omits `drag_t`.
  3. `export_active_panel_png` (`app.rs:229`) always reads `self.panels[idx]` instead of `vol3d_interactive` when `vol3d_showing_interactive` is true, exporting a stale pre-motion frame.

#### B-33: Playback trapped in `Preparing` on 1-timepoint datasets, hidden-channel bypass & demand desync
- **Machine / Invariant**: SM-13 (`I13.1`–`I13.3`)
- **Evidence**: `crates/m4d-viewer/src/playback.rs:159-162, 215-217, 261-264`, `crates/m4d-app/src/{app_actions.rs:373-375, viewer_bar.rs:236, seg_ui.rs:179, vr_ui.rs:268}`, `crates/m4d-viewer/src/session.rs:253-269, 345-352, 543-552, 740`.
- **Reachable Traces**: Pressing `Space` on a 3D (`timepoint_count == 1`) dataset sets `PlaybackPhase::Preparing`; `advance_ready` returns `None` without pausing -> hidden infinite 4ms spinloop, forcibly degraded 3D LOD (45% budget / 160-slot cap), disabled `"Clear label at this timepoint"`. Pressing `Space` or VR Play with 0 visible intensity channels bypasses `any_visible`. Slice/camera demand changes omit `playback.reprepare()`, and RAM-only playback advances `state.timepoint` ahead of `displayed_timepoint` (breaking `pick_panel`).

#### B-34: Slice navigation moves 3D camera without dirtying `Volume3D` & hidden `active_panel`
- **Machine / Invariant**: SM-15 (`I15.2`)
- **Evidence**: `crates/m4d-viewer/src/commands.rs:183-191, 298-304, 365-450`, `crates/m4d-viewer/src/session.rs:350, 687-726`.
- **Reachable Trace**: With default `show_slice_planes_3d = false` and `show_axes = false`, `PanSlice` / `ZoomSlice` / `ScrollSliceDepth` update `state.camera.target_world = state.slices.cursor_world` without calling `mark_panel_dirty(PanelKind::Volume3D)` (`commands.rs:375, 406, 415`). The 3D panel shows the old camera while `pick_panel(Volume3D)` and `present_volume_hover_only` use the new camera -> wrong 3D picking coordinates and floating misaligned hover aid. Also `SetLayout` leaves `active_panel` pointing to a hidden panel (breaking WASD & screenshots), and `CenterSlicesOn`/`SetSliceCursor`/`ResetSlices` desync `camera.target_world` vs `slices.cursor_world`.

#### B-35: VR `Fault`/`Suspended` oscillation, uncanceled authoring on exit/recenter & incomplete disconnect resets
- **Machine / Invariant**: SM-17 (`I17.1`, `I17.2`, `I17.4`)
- **Evidence**: `crates/m4d-vr/src/lib.rs:209-213, 260-325, 537, 605-614`, `crates/m4d-vr/src/authoring.rs:48-60, 87-143`, `crates/m4d-app/src/app.rs:190-198`, `crates/m4d-app/src/viewer_input.rs:243-251`.
- **Reachable Traces**:
  1. `render_and_encode` error sets `VrSessionState::Fault`, but `latest_pose` stays `Some` and next pose/tick overwrites `Fault -> Active` (`:277`) and retries failing encode every 8ms.
  2. `Suspended` (`SessionEvent(3)`) is never sent by `app.js` (`visibilitychange` unhandled) and is ignored by `lib.rs:325` (keeps running authoring & streaming).
  3. `VrController::stop()` and `SessionEvent(5)` fail to call `act.authoring.cancel_active(session)` -> returning to desktop silently commits abandoned VR stroke (`viewer_ui.rs:129`) and leaves `drag_track_override` armed (so the next plain mouse orbit/pan release overwrites SQLite at `viewer_input.rs:244`); re-entering XR teleports the track to the user's hand.
  4. Active VR stroke/track drag is not canceled on headset recenter (`reference_reset_seq` / `placement_seq` jump) or playback timepoint advance. `Disconnected` leaves stale `rig.grab`, `slice.placing_active`, button edge detectors, `fps`, and `CreditPipeline` timers.

#### B-36: VR slice confirm fires authoring, passthrough desync, menu drop, keyboard trap & HW encoder thrash
- **Machine / Invariant**: SM-17 (`I17.3`, `I17.4`), SM-16 (`I16.4`)
- **Evidence**: `crates/m4d-vr/src/lib.rs:116-131, 376-457`, `slice.rs:73-125`, `rig.rs:284-319`, `menu/mod.rs:179-263`, `menu/keyboard.rs:55-66, 137-165`, `stereo.rs:180-245, 311-322, 438-444`, `lan/tls.rs:58-68`.
- **Reachable Traces**:
  1. Pulling right trigger to confirm `Place slice` sets `placing_active = false` (`slice.rs:121`), immediately making `allow_authoring = true` (`lib.rs:425`) on the same tick -> simultaneously fires brush/fill/track edit. `set_mode(Off)` leaves `placing_active = true` (permanent 0.75× scale + blocked authoring); right-grip slice drag doesn't block authoring; `begin_place_gesture` from `Off` keeps hardcoded `half_extent_m`.
  2. `prefs.passthrough` is never synced from `SessionEvent(1/2)` / `pose.mode_ar` -> checkbox is inverted when entering AR from headset.
  3. `VrMenuSurface::step_and_render` is skipped when `!can_send_menu` (dropping quick trigger clicks during 33ms/1-credit window) and leaves `prev_trigger_down = true` across hide/show; `VirtualKeyboard` steals focus back on every frame (`keyboard.rs:138`) preventing field switch/dismiss, and `"Clear"` sends `Key::A` press without release; sweeping laser over menu mid-grab aborts `DatasetRig` grab and resets `cancel_latched`; `NaN` in pose poisons `DatasetRig::pose`; `StereoPipeline` retries a failed HW encoder on every `interactive_scale` resize; `tls.rs` reloads expired 365-day certs indefinitely.

#### B-37: Multi-tab rollback blank screen & unvalidated session resume
- **Machine / Invariant**: SM-19 (`I19.2`), SM-14 (`I14.1`)
- **Evidence**: `crates/m4d-app/src/tab_ops.rs:316-318, 341-343, 497-502`, `crates/m4d-app/src/app.rs:376-379`, `app_shell.rs:73-76, 296-313`, `crates/m4d-viewer/src/session_lifecycle.rs:55-104`, `crates/m4d-app/src/viewer_bar.rs:476-479`.
- **Reachable Traces**:
  1. Switching tabs (`switch_tab_unchecked`) or opening in new tab (`open_package_unchecked`) parks Tab A (`DormantDataset`), fails on target, and runs `let _ = self.activate_current_tab(gpu);` to roll back Tab A. If re-activating Tab A also fails (unmounted disk / VRAM OOM), `active_tab` stays pointing to `DormantDataset` with `session == None` -> `draw_start_or_import` renders a permanent blank central panel with no error displayed.
  2. `ViewerSession::resume` never validates that the reopened package still has matching `package_identifier`, channel count, or timepoint count -> if overwritten on disk with fewer channels while parked, `viewer_bar.rs:479` panics with index out of bounds.

#### B-38: Import wizard worker panic lock, open-tab overwrite panic, sticky overwrite & warnings escape
- **Machine / Invariant**: SM-20 (`I20.1`)
- **Evidence**: `crates/m4d-app/src/import_state.rs:68, 221-263, 275-359`, `crates/m4d-app/src/import_ui.rs:99-131, 241-244, 576-640`, `crates/m4d-app/src/app_shell.rs:180-202`, `tab_ops.rs:57-117`.
- **Reachable Traces**:
  1. Packaging thread panic drops `dtx`; `import_state.rs:246` ignores `TryRecvError::Disconnected`, locking the wizard permanently in `Running`. `start()` also lacks `if self.running.is_some()` guard.
  2. Packaging with `confirm_overwrite = true` can overwrite a `.m4d` package currently open/parked in another tab (causing OOB panic on resume, see B-37). `confirm_overwrite` is never reset when editing `package_file_name` or `destination_dir`.
  3. `"Back"` and tab-switch/close/quit guards ignore `pending_warnings.is_some()`, allowing exit while leaving the unapproved published package on disk; `"Decline"` runs `remove_dir_all`, wiping an overwritten destination; `shared_owner` predicate differs between `import_ui.rs:241` and `import_state.rs:280`, silently applying a hidden mask.

#### B-39: Blocking modals fail to isolate viewer UI, VR entry & async dialog races
- **Machine / Invariant**: SM-19 (`I19.4`), SM-20 (`I20.2`)
- **Evidence**: `crates/m4d-app/src/app.rs:177-188, 315-428, 456-586`, `tab_ops.rs:183-249`, `modals.rs:77-89, 169-181, 314-445`, `app_actions.rs:220-252, 490-538, 612`.
- **Reachable Traces**:
  1. Menu bar, sidebar, channels bar, viewports, `duplicate_notice`, and keyboard shortcuts remain enabled while `tab_confirm`, `modals.has_blocking_modal()`, or `Recover Unsaved Session` is open -> user can Enter VR over `tab_confirm` (then confirm close/switch tearing down VR), mutate timepoint/undo/tools behind modals, double-consume `Escape`, or switch seg/track channel before confirming `ConfirmAction::ClearAll*` (wiping the wrong channel!).
  2. `enter_vr` fails to reset `dialog_ch`, `modals`, `pending_tiff_export`, `duplicate_notice`, and `focus_roi.editing`; `poll_dialogs` still runs at `app.rs:315` while VR is active.
  3. Non-modal native dialog races: reordering/deleting channels while a pick dialog is open overwrites the wrong `channel_idx` or wipes `pending_warnings`; canceling Export TIFF (`None`) leaks `pending_tiff_export`; overlapping single+range Export TIFF dialogs steal each other's `pending_tiff_export`; switching seg channel mid-dialog exports the wrong channel.
  4. `ImportFromSegModal` fails to refresh `selected_labels`/`target_name` when switching source channel, and `CopySegModal`/`ImportFromSegModal` swallow errors silently; `tab_confirm` stays stale if a background fill/import finishes before confirmation.

---

### Priority P2 — Medium (Resource Leaks, Suboptimal Fallbacks, Secondary Desyncs)

#### B-40: `VolumeRenderer::resize_atlas_budget` leaves `page_table` & `DirectBrickDir` stale
- **Machine / Invariant**: SM-08 (`I08.1`, `I08.2`)
- **Evidence**: `crates/m4d-render/src/renderer.rs:286-292`, `crates/m4d-render/src/atlas.rs:402-414, 473-495`, `crates/m4d-render/src/mask_pool.rs:144-149`.
- **Trace**: `resize_atlas_budget` replaces `ScalarAtlas` with an empty atlas + 4-byte dummy `MaskPool` without clearing `self.page_table` (keeping `content_version` unchanged so `DirectBrickDir` stays valid). Any render call before `ResidencyManager` calls `update_page_table(&[])` reads out-of-bounds of the 4-byte `mask_pool`. `ScalarAtlas::clear` also fails to clear GPU mask headers or bump `generation`.

#### B-41: `LabelAtlas` LRU evicts MRU chunks & page OOM fails permanently
- **Machine / Invariant**: SM-08 (`I08.3`)
- **Evidence**: `crates/m4d-render/src/label_atlas.rs:219-242, 303-339`.
- **Trace**: Erasing a chunk (`all_zeros`) removes it from `resident` without removing it from `lru`; repainting pushes a duplicate. When full, `acquire_slot` pops the stale front entry and evicts the newly repainted MRU chunk. On page-allocation OOM (`:324`) when `pages.len() > 0`, `acquire_slot` propagates `Err` instead of capping `max_pages` and falling back to LRU eviction.

#### B-42: Persistent staging buffers wedged `Mapped` & `GpuPassTimer` panics on error/overflow
- **Machine / Invariant**: SM-09 (`I09.1`, `I09.2`)
- **Evidence**: `crates/m4d-render/src/nv12.rs:449-470`, `crates/m4d-render/src/profiler.rs:74-133`.
- **Trace**: `get_mapped_range()` error returns before `staging_buf.unmap()`, wedging persistent VR staging ring buffers in `Mapped` state (wgpu validation panic on next copy/map). Any error in `GpuPassTimer::resolve_and_read` skips `self.passes.clear()`, causing a subsequent `assert!(idx < self.max_passes)` panic in `alloc_pair` (which returns `Option` as if overflow is non-fatal).

#### B-43: `RenderCache` VRAM retention leak, adapter limit validation & shared pass uniforms
- **Machine / Invariant**: SM-08 (`I08.4`)
- **Evidence**: `crates/m4d-render/src/render_volume.rs:244-296, 317-353`, `context.rs:117-138, 180-258`, `target.rs:42-43, 90-91`, `nv12.rs:295-340`, `alpha_pack.rs:169-218`.
- **Trace**: `volume_bgs` (cap 8) and `sp3d_slots` hold `BindGroup` references to destroyed `OffscreenTarget`s across resizes (pinning up to 7 old targets in VRAM). `GpuContext::from_adapter` accepts adapters below the shader's 8 storage-buffer / 14 sampled-texture requirement; `OffscreenTarget` doesn't clamp to `max_texture_dimension_2d`; `read_rgba8_texture` panics on 0 dims; `RgbaToNv12Pass`/`R8AlphaPackPass` clobber their single `uniform_buf` if encoded twice before `queue.submit`.

#### B-44: Focus ROI `draft_bounds` leaks & dual-range slider stuck handle
- **Machine / Invariant**: SM-15 (`I15.1`), SM-20 (`I20.3`)
- **Evidence**: `crates/m4d-viewer/src/commands.rs:606-644, 747-753`, `crates/m4d-app/src/focus_ui.rs:148-157`, `crates/m4d-app/src/app_actions.rs:337-342`, `crates/m4d-app/src/widgets.rs:265-297`.
- **Trace**: `ToggleMeasurement` sets `focus_roi.editing = false` without committing/clearing `draft_bounds`. Pressing digit `1` while dragging a Focus slider switches `sidebar_tab` away from `Render`, permanently stranding `draft_bounds` (rendered box diverges from effective focus clip). `SetFocusRoiActive(false)` clears `draft_bounds` while leaving `editing = true`. Single-clicking `show_dual_range_slider` stores `active_handle` in egui temp data without `drag_stopped()` ever clearing it.

---

### Priority P3 — Low (API Validation, Edge-Case Panics & Minor UI Polish)

#### B-45: API NaN/overflow guards and minor UI cleanup defects
- **Machines**: SM-06, SM-13, SM-15, SM-17, SM-19, SM-20
- **Evidence**:
  - `m4d-annotations`: `brush.rs:34, 95-153` (`NaN` radius/coords, zero-dim `.clamp(0, -1)` panic, out-of-bounds 2D disk painting boundary face); `fill.rs:67-77, 208` (`integer_bounds(NaN)` returns `Some((0,0))`, `max_radius_voxels` i64 square overflow); `fill_seed.rs:115-177` (unvalidated DDA origin); `morphology.rs:144, 170-181` (uncapped radius / `i32::MIN`); `labels.rs:374` (`NaN` opacity fails SQLite `NOT NULL`); `label_chunks.rs:141` (`apply_l0_edits` doesn't validate `lod == 0` and slice len).
  - `m4d-viewer`: `commands.rs:457-464, 556-559` (OOB `SetSelection`, unclamped `SetClipBounds`); `params.rs:155-165` (`ClipBounds::clamped` panics on `NaN`); `playback.rs:113-118` (`set_fps(NaN)` panics); `session.rs:667-675, 745` (`has_selected_track` forces 1ms repaint spin instead of 66ms pulse interval).
  - `m4d-app` / `m4d-vr`: `app_shell.rs:28-55` (`PanelTargetSlot::ensure_size` `64×64` first-registration returns `false`); `start_ui.rs:67-99` / `app_shell.rs:384-397` (`settings_open` leaks Start->Import); `tab_ops.rs:384-402` (`close_package` omits `tab_confirm`, `vol3d_showing_interactive`, `needs_repaint`); `vr_ui.rs:247-253, 335-351` (unconfirmed VR `"Clear all"`, silent VR theme change, dead `"Import from segmentation..."` button in VR); `m4d-vr/src/lib.rs:517` (playback in VR doesn't mark VR menu dirty); `lan/server.rs:297-314` (`read_http_head` lacks total deadline and `shutdown` check).

---

## Part 3: Grouped Remediation Issues

| Issue | Priority | Title | Bug IDs | Crates / Areas | Regression Test Plan | Status |
| --- | --- | --- | --- | --- | --- | --- |
| **#1** | **P0** | Crash recovery, lockfile lifecycle & annotation session durability | B-01, B-02, B-03, B-04 | `m4d-annotations/session.rs`, `m4d-viewer/annotations.rs`, `m4d-app/app.rs` | Boundary tests: track-only crash recovery, concurrent `find_recoverable`/`recover`/`discard`, clean drop releases lock before dir removal, recovered channels start dirty, failed recovery preserves `recoverable` list & surfaces error | Fixed |
| **#2** | **P0** | GPU residency pinning budget, `BrickCache` error completion & slice plan hashing | B-05, B-06, B-07, B-08 | `m4d-viewer/{brick_cache,residency,residency_gpu,residency_present,compile}.rs`, `m4d-render/atlas.rs` | Boundary tests: tight-VRAM playback `Preparing` convergence & tail warming without evicting published bricks, corrupt/missing shard brick error clears `in_flight` without spinloop, oblique slice interior-brick hash sensitivity, RAM budget shrink preserves published bricks | Fixed |
| **#3** | **P0** | VR LAN atomic takeover, generation filtering & flow-control credit integrity | B-09, B-10, B-11, B-12 | `m4d-vr/src/{lan/server,lan/pipeline,backend,lib,controller_frame,menu/mod}.rs` | Boundary & E2E VR tests: concurrent/rapid session takeover preserves `outbound_slot` & ignores stale `ClientDisconnected`/`Pose`/`SessionEvent`, duplicate `PairRequest` on paired WS, dropped stereo frame forces IDR, failed menu send releases credit & retains dirty state, `SessionEvent(1/2)` resets credits, `stop()` flushes `CTRL_DISCONNECT` | Fixed |
| **#4** | **P0** | WebXR JS receiver decoder state machine, reconnect reset, leak & WASM recovery | B-13, B-14, B-15, B-16 | `crates/m4d-vr/receiver/{app,decode,zstd-worker,gl}.js`, `m4d-vr/src/lan/pipeline.rs` | Node.js + protocol boundary tests: reconnect resets `shown*Seq`/`ring`/`alphaBySeq`, monotonic frame emission rejects out-of-order regression, watchdog does not loop after delta drop, `alphaBySeq` stays bounded on dropped non-keyframes, poisoned `wasmPromise` resets on fetch failure, duplicate `connectWs` ignores old socket close | Fixed |
| **#5** | **P0** | Annotation store integrity: LRU eviction, Undo/Redo purging, atomic transactions & track imports | B-17, B-18, B-19, B-20 | `m4d-annotations/src/{labels,label_chunks,tracks,tracks_io,tracks_csv,seg_to_tracks,undo}.rs` | Boundary tests: >256-chunk repeated reads evict cleanly & preserve `peek_cached_voxel`, `TracksStore::import_sqlite`/CSV/seg-to-tracks preserve `parent_id` (including forward refs) & survive Undo/Redo without point loss, delete/clear purges undo & avoids ID-reuse corruption, single-tx L0+LOD & undo/redo rollback safety | Fixed |
| **#6** | **P0** | Hardware video encoder memory safety, resource cleanup & bitstream state machines | B-21, B-22, B-23, B-24 | `m4d-video-enc/src/{videotoolbox,mediafoundation,vaapi,nvenc}.rs` | Boundary tests: VA-API >16-frame monotonic POC verification & error cleanup, NVENC `pending_idr` preserved on failure & safe reconfigure, VideoToolbox mutex-guarded callback sink + `vt_complete_frames` on drop, MediaFoundation clean error teardown & `NEED_MORE_INPUT` keyframe handling | Fixed |
| **#7** | **P0** | Packaging atomic publish, multi-channel timepoint validation & `IndexReader` hardening | B-25, B-26, B-27 | `m4d-format/src/{package,index}.rs`, `m4d-packaging/src/{pipeline,tiff_source,mrc_source,background_flood,hierarchy}.rs` | Boundary tests: safe backup-swap overwrite & shard fsyncs, `start_new_shard` flush error recovery, `(T=1, T=N)` row-order-independent validation rejection, zero-dim/OOB-IFD TIFF rejection, identity calibration `source_range` round-trip, malformed `index.bin` (`gx*gy*gz != brick_count`) returns `Err` instead of panic & lazy-mode CRC verification | Fixed |
| **#8** | **P1** | Segmentation authoring concurrency, morphology close, TIFF export & selection sync | B-28, B-29, B-30 | `m4d-annotations/src/{morphology,export_tiff,fill,fill_erase,labels,tracks}.rs`, `m4d-viewer/src/{annotations,annotations_edit,annotations_gpu}.rs`, `m4d-app/src/{viewer_bar,seg_ui,tracks_ui,vr_ui}.rs` | Boundary & desktop E2E tests: channel/label delete cancels `pending_fill` & `active_stroke`, mid-stroke full resync + LOD 2+ multi-move preview, `MorphOp::Close` preserves neighbors, flushed atomic TIFF export & Windows-safe `save_atomic`, `read_only` enforcement, channel switch/delete keeps `selection`/`active_*` synced, LOD >= 1 3D label picking | Fixed |
| **#9** | **P1** | Desktop repaint scheduling, 3D motion settle & floating chrome drag release | B-31, B-32 | `m4d-app/src/{main,app,dialogs,viewer_ui,viewer_input}.rs`, `m4d-viewer/src/session.rs` | Desktop E2E tests: wheel zoom settles back from 0.75× to 1.0× via `next_repaint_wait`, `"Enter VR"` & VR desktop prefs trigger redraw without extra input, releasing 3D/track drag over floating chrome clears `is_interacting` & commits/clears `drag_track_override`, screenshot reads active interactive 3D target | Fixed |
| **#10** | **P1** | Playback invariants & 2D/3D camera synchronization | B-33, B-34 | `m4d-viewer/src/{playback,commands,session}.rs`, `m4d-app/src/{app_actions,vr_ui}.rs` | Boundary & desktop E2E tests: `Space` on 1-timepoint dataset or 0 visible channels stays `Stopped`, `PanSlice`/`ZoomSlice`/`ScrollSliceDepth` dirty `Volume3D` when sections/axes are off, `SetLayout` updates hidden `active_panel`, navigation triggers `playback.reprepare()` | Fixed |
| **#11** | **P1** | VR interaction state machines: `Fault`/`Suspended`, slice-vs-authoring arbitration & cleanup | B-35, B-36 | `m4d-vr/src/{lib,slice,rig,authoring,stereo,menu/mod,menu/keyboard,lan/tls}.rs`, `receiver/app.js` | Rig/authoring & E2E VR tests: `Fault` does not oscillate to `Active`, `Suspended` halts streaming & cancels authoring, `stop()`/`SessionEvent(5)`/recenter/playback cancel active strokes & drags, slice-confirm consumes right trigger, `set_mode(Off)` clears `placing_active`, `prefs.passthrough` syncs with XR mode, menu click buffering & keyboard focus release, HW encoder failure latches fallback | Fixed |
| **#12** | **P1** | Multi-tab rollback safety, Import Wizard hardening & blocking modal isolation | B-37, B-38, B-39 | `m4d-app/src/{tab_ops,app,app_shell,import_state,import_ui,modals,app_actions}.rs`, `m4d-viewer/src/session_lifecycle.rs` | Desktop E2E tests: double activation failure falls back to `Start` tab with visible error, `resume` validates changed manifest, wizard handles worker panic & blocks overwriting open tabs & resets `confirm_overwrite` on dest change, blocking modals disable viewer UI/shortcuts/VR entry, `ConfirmAction` binds channel ID, `ImportFromSegModal` refreshes labels on source switch, `enter_vr` clears transient modals/dialogs | Fixed |
| **#13** | **P2** | `m4d-render` resource lifecycle: atlas resize, `LabelAtlas` LRU/OOM, staging unmap & cache leaks | B-40, B-41, B-42, B-43 | `m4d-render/src/{renderer,atlas,mask_pool,label_atlas,nv12,profiler,render_volume,context,target}.rs` | Boundary GPU tests: `resize_atlas_budget` clears `page_table` & `DirectBrickDir`, `LabelAtlas` erase/repaint LRU & OOM eviction fallback, `read_staging_buffer`/`GpuPassTimer` error cleanup without wedging `Mapped` or panicking, `RenderCache` evicts destroyed targets | Fixed |
| **#14** | **P2/P3** | Focus ROI draft cleanup, widget states & boundary NaN/overflow validation | B-44, B-45 | `m4d-viewer/src/{commands,commands_params,playback,session,session_render}.rs`, `m4d-render/src/params.rs`, `m4d-app/src/{app,app_actions,app_shell,widgets,tracks_ui,vr_ui}.rs`, `m4d-annotations/src/{brush,fill,fill_seed,morphology,labels,label_chunks}.rs` | Boundary & E2E tests: `ToggleMeasurement` & sidebar tab switch commit/clear `draft_bounds`, dual-range slider click clears `active_handle`, `NaN`/zero-dim/overflow inputs safely rejected across brush/fill/morphology/commands/playback, track pulse uses 66ms wait instead of 1ms spin | Fixed |
