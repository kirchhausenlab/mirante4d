# State Machines & Concurrency Invariants

Concise reference of explicit and implicit state machines across Mirante4D's eight Rust crates and embedded WebXR JavaScript receiver. Current open defects are tracked in [docs/issues.md](issues.md).

## Thread Ownership & IPC

| Thread / Context | Owned State Machines | Synchronization / IPC |
| --- | --- | --- |
| **Desktop Main Thread** | SM-05..10, SM-12..15, SM-17, SM-19..20 | Single-threaded owner of `wgpu::Device`/`Queue`, `egui`, `ViewerSession`, `VrController`; woken via `EventLoopProxy<UserEvent>` (`Vr`, `Dialog`, `Background`) |
| **Brick Decode Pool** (`1..=8` threads) | SM-11 (`BrickCache` workers) | `crossbeam-channel` `req_tx`/`res_rx`, `Arc<AtomicU64>` generation, coalesced `Background` wakeup (`AtomicBool` + callback, 16 ms fallback poll), `Arc<PackageReader>` (`Mutex<FdCache>`, `Mutex<BlockCache>`) |
| **Packaging Worker** (1 per active import) | SM-01 (`PackageWriter`), SM-03 (`run_packaging`) | `Arc<AtomicBool>` cancel, `progress_rx`/`done_rx`, `Background` completion wakeup (33 ms fallback poll), Rayon pools |
| **Seg Job Worker** (1 per active fill/morph) | SM-14 (`PendingSegJob`) | `Arc<AtomicBool>` cancel, `Arc<AtomicUsize>` progress, `mpsc` result, `Background` completion wakeup (33 ms fallback poll) |
| **Native File Dialog Threads** | SM-20 (`NativeDialogProvider`) | `DialogChannel { tx, rx }` + optional wakeup callback |
| **Telemetry Thread** (1 OS thread) | SM-04 (`TelemetryMonitor`) | `AtomicBool` `active`/`stop`, `Arc<(Mutex<u64>, Condvar)>`, `Mutex<SystemTelemetry>` |
| **LAN VR Threads** (1 accept + `<= 16` conns) | SM-16 (`LanServer` + per-WS sessions) | `SessionSlot { next_gen, current: Option<ActiveSession { generation, stop, out_tx, ctrl_tx }> }` paired with `ServerShared::active_gen: Arc<AtomicU32>` (updated under the `session_slot` mutex), `shutdown`, `event_tx`, bounded(8) `out_tx`, dedicated `ctrl_tx` |
| **Headset Browser + Web Worker** | SM-18 (`app.js`, `FramePipelineDecoder`, `XrGlRenderer`, `zstd-worker.js`) | `wss://` binary protocol, WebCodecs `VideoDecoder` callbacks, `Worker.postMessage` |

---

## State Machine Catalog

### Format, Packaging & Telemetry

- **SM-01 — `PackageWriter` & Atomic Publish** (`m4d-format/src/{package,os}.rs`)
  - *States:* `StagingIdle` → `WritingShard` ⇄ `RollingShard` → `Finalizing` → `Published` | `AbortedDrop`.
  - *Invariants:* `BrickRecord` offsets match flushed/fsynced shard bytes; `finish(overwrite=false)` refuses existing paths; `finish(overwrite=true)` uses backup-and-rollback rename; `Drop` cleans up `temp_dir`.
- **SM-02 — `IndexReader` & Shard FD Cache** (`m4d-format/src/{index,package}.rs`)
  - *States:* `EagerLoaded (body <= 64 MiB)` | `LazyPaged (block cache, verified CRCs)`.
  - *Invariants:* Every `LevelSection` has valid non-zero geometry (`gx * gy * gz == brick_count`) and unique `(t, c, lod)`; `fd_cache` stays `<= 64` open descriptors.
- **SM-03 — Packaging Pipeline** (`m4d-packaging/src/{pipeline,pipeline_types,pipeline_seg,tiff_source,mrc_source,background_flood,hierarchy}.rs`)
  - *States:* `Inspecting` → `Calibrating` → `Building` → `Finalizing` → `Done` | `Aborted`.
  - *Invariants:* Non-repeated channels share identical dims and `T`; `source_range` matches `[quant_min, quant_max]`; `cancel` aborts long phases cleanly without leaving partial destinations.
- **SM-04 — `TelemetryMonitor`** (`m4d-format/src/telemetry.rs`)
  - *States:* `Parked` ⇄ `ActiveSampling (1 Hz)` → `Stopped`.
  - *Invariants:* Zero CPU polling when `active == false`; condvar sequence prevents lost wakeups; `Drop` joins cleanly.

### Annotations & Durability

- **SM-05 — Annotation Session Dir, Lock & Crash Recovery** (`m4d-annotations/src/session.rs`, `m4d-viewer/src/annotations.rs`)
  - *States:* `Scanning` → (`PendingRecovery` | `ActiveLocked`) → `CleanClosing` → `Removed` | `CrashedRetained`.
  - *Invariants:* Exclusive `session.lock` is held across inspection/open/recovery/discard and dropped before `remove_dir_all` (Windows safe); both segmentation-only and track-only crashed sessions are discovered and recovered as dirty; failed recovery preserves `recoverable` and surfaces the error.
- **SM-06 — `SegmentationStore`** (`m4d-annotations/src/{labels,label_chunks,label_io,undo,morphology,morphology_edt,export_tiff}.rs`)
  - *States:* `Clean` ⇄ `Dirty(UndoAvail / RedoAvail)` with 256-chunk LRU cache and bounded undo history (`50` steps / `256 MiB`).
  - *Invariants:* L0 and coarse LODs commit in one SQLite transaction; undo/redo stacks mutate only after commit; channel/label deletes purge stale undo entries and monotonic IDs prevent reuse collisions; `read_only` channels block edits/undo, and `locked` labels block brush/fill/morphology/undo (*caveat:* `delete_label` and `clear_label_at_t` currently omit store-layer `locked` guards; see [issues.md](issues.md) `I-20`).
- **SM-07 — `TracksStore`** (`m4d-annotations/src/{tracks,tracks_io,tracks_csv,seg_to_tracks}.rs`)
  - *States:* `Clean` ⇄ `Dirty` with 50-step `TrackUndoOp` stack.
  - *Invariants:* Referential and acyclic `parent_id` integrity; atomic transactional imports preserving forward-referenced lineage without corrupting existing undo history; channel clears/deletes purge stale undo entries (*caveat:* `delete_track` and `TracksStore::undo`/`redo` currently omit store-layer `locked` guards; see [issues.md](issues.md) `I-20`).

### Rendering & Video Encoding

- **SM-08 — `VolumeRenderer`, Atlases, `MaskPool` & `RenderCache`** (`m4d-render/src/{renderer,atlas,page_table,mask_pool,label_atlas,brick_dir,render_volume}.rs`)
  - *States:* Dynamic paged `ScalarAtlas` (`<= 8` pages) + `MaskPool`, `LabelAtlas` (`<= 4` pages), `GpuPageTable`, cached bind groups (`RenderCache`).
  - *Invariants:* `resize_atlas_budget` and `clear` invalidate `page_table`, `DirectBrickDir`, and `MaskPool` headers; `LabelAtlas` compacts stale LRU entries and falls back to eviction on page OOM; `RenderCache` evicts destroyed `OffscreenTarget`s.
- **SM-09 — GPU Staging Readback & `GpuPassTimer`** (`m4d-render/src/{context,nv12,alpha_pack,profiler}.rs`)
  - *States:* Staging buffer `Unmapped` ⇄ `PendingMap` → `Mapped`; `GpuPassTimer` `Idle` ⇄ `Recording`.
  - *Invariants:* `unmap()` runs only while `Active` (or on `poll` failure for reused staging buffers when `try_recv()` is `Empty | Ok(Ok(()))`), never when `Idle` or disconnected; `GpuPassTimer` clears `passes` on both success and failure and returns `None` on overflow.
- **SM-10 — Hardware Video Encoders** (`m4d-video-enc/src/{nvenc,vaapi,videotoolbox,mediafoundation,lossless}.rs`)
  - *States:* `Uninitialized` → `Ready(pending_idr)` ⇄ `Encoding` ⇄ `Reconfiguring` → `Dropped`.
  - *Invariants:* `pending_idr` clears only after an IDR packet succeeds; partial init/encode/reconfigure errors clean up FFI/COM/VA/CF handles; `Drop` drains async callbacks before freeing state.

### Headless Viewer Core

- **SM-11 — `BrickCache`** (`m4d-viewer/src/brick_cache.rs`)
  - *States (per key):* `Uncached` → `InFlight (cap 1024)` → `Cached (Void | Constant | RawBytes | Failed)`.
  - *Invariants:* Every in-flight key completes (including I/O error completion) or cancels on generation bump; `ram_used_bytes` tracks live cache; published keys stay pinned across `resize_ram_budget`; `retry_failed()` clears `Failed` entries and `last_error` (including 1-T datasets) so re-submitted bricks replace `ENTRY_VOID`; coalesced `wake_pending` fires `Background` wakeup and resets before `try_recv()` drain.
- **SM-12 — `ResidencyManager`** (`m4d-viewer/src/{residency,residency_gpu,residency_present,compile}.rs`)
  - *States:* `Unpublished` → `CoarseFallback` → `TargetPublished` → `TargetPlusTailWarming` → `Settled`.
  - *Pinning Regimes:* `Coexist` (`pub + target <= cap`), `CoarseBridge` (`!playing && pub + coarse <= cap`), `HardSwap` (`!oversubscribed && target RAM-ready`), `HoldWait` (fallback).
  - *Invariants:* Pinning and uploads respect `atlas_capacity` without evicting live published bricks; `FrameBrickPlan::signature_hash` covers all slice/volume bricks; slice fallback requires spatial coverage; `HardSwap` retains `update_page_table(gpu, &[])` to prevent brick aliasing while desktop `published_panel_targets` (`OffscreenTarget::unique_id`) and VR `StereoResidencyReport::has_published` hold already-published pixels until the new target publishes (never holding across resize, layout change, tab switch, or VR reconnect; `app_viewer.rs` freezes `vol3d_interactive` switching and `session_render.rs` skips held `slice_planes_for_3d` attachments while unpublished); `more_gpu_work_ready` drives immediate continuation only for active GPU uploads/publishes.
- **SM-13 — `PlaybackController`** (`m4d-viewer/src/playback.rs`)
  - *States:* `Stopped` → `Preparing` → `Advancing` ⇄ `Delayed` → `Stopped`.
  - *Invariants:* `timepoint_count <= 1` or zero visible intensity channels stays `Stopped`; demand/navigation changes while playing call `reprepare()`; `next_frame_wait()` returns exact remaining durations (including `Duration::ZERO` when due).
- **SM-14 — `ViewerSession` Lifecycle, Active Stroke & Async Seg Jobs** (`m4d-viewer/src/{session,session_lifecycle,annotations,annotations_edit,annotations_jobs,annotations_gpu,seg_stroke}.rs`)
  - *States:* `ViewerSession` ⇄ `ParkedSession` → `Closed`; `active_stroke: Idle | Active`; `pending_job: Idle | Fill | Morph`.
  - *Invariants:* `resume` validates `package_identifier` and reconciles dimensions/channels; destructive mutations and VR transitions cancel or commit strokes/jobs cleanly (timepoint changes are gated only on `has_active_seg_stroke()` while jobs commit to captured `params.t`); full label resync preserves active stroke previews across all LODs; `finish_seg_stroke` sets `full_sync_needed = true` on SQLite commit failure so preview voxels are cleared on next sync; centralized `undo_tracks`/`redo_tracks` block during active drags and reconcile `active_track_id`/`hovered_track_id`/`drag_track_override`.
- **SM-15 — `ViewerState` Reducer** (`m4d-viewer/src/{state,commands,commands_params,focus,camera_state}.rs`)
  - *States:* `FocusRoiState` (`None` → `EditingEmpty` → `BoxDefined` → `Active` ⇄ `ActiveDraft`), `MeasurementState`, `LayoutMode`, 3D motion settle timer.
  - *Invariants:* `focus_roi.editing` and `measurement.active` are mutually exclusive; leaving editing commits/clears `draft_bounds`; `active_panel` is always visible in `layout`; slice cursor moves dirty `Volume3D`.

### VR Host, WebXR Receiver & Desktop Shell

- **SM-16 — `LanServer` & `CreditPipeline`** (`m4d-vr/src/lan/{server,pipeline,tls}.rs`, `m4d-vr/src/backend.rs`)
  - *States:* `Listening` → `WsUnpaired (5s timeout)` → `WsPaired(gen)` → `Closed`; `CreditPipeline` (`<= 2` stereo frames, `<= 1` menu frame, `1500 ms` watchdog).
  - *Invariants:* Takeover atomically swaps `SessionSlot` (`next_gen`, `current: Option<ActiveSession>`) and updates `ServerShared::active_gen` under the `session_slot` mutex; inbound/outbound traffic is strictly generation-filtered; failed sends release credits and force IDR on dropped video; `shutdown` flushes `CTRL_DISCONNECT` (*caveat:* LAN DoS/queue/PIN limits tracked in [issues.md](issues.md) `I-14`).
- **SM-17 — `VrController`, Rigs, Authoring & Menu** (`m4d-vr/src/{lib,controller_frame,session,stereo,rig,slice,authoring,input}.rs`, `m4d-vr/src/menu/{mod,keyboard}.rs`)
  - *States:* `VrSessionState { Inactive, Pairing, Connecting, Active, Suspended, Fault(String) }`; `VrSliceMode { Off, ClipAndSlice, ClipOnly, SliceOnly }`.
  - *Transitions (`VrSessionState` & `SessionEvent` codes `1..5`):* `Inactive → Pairing` (`start_lan*`); `Pairing → Connecting` (`Paired`); `Connecting → Active` (`Pose` or `SessionEvent 1=VR / 2=AR`); `Active → Suspended` (`SessionEvent 3=Suspend`, halts streaming/authoring); `Suspended → Active` (`SessionEvent 4=Resume`); `Active | Suspended → Connecting` (`SessionEvent 5=End`); `Active → Fault(msg)` (encode error; stays latched until reconnect/stop); `Any → Pairing` (`Disconnected`); `Any → Inactive` (`stop`).
  - *Invariants:* Streaming/authoring run only in `Active`; `Fault` does not oscillate back to `Active`; exit/disconnect/suspend/recenter/timepoint-advance cancel active strokes and drags; right-trigger input arbitrates Menu > Grab > Slice > Authoring.
- **SM-18 — WebXR JS Receiver** (`m4d-vr/receiver/{app,decode,zstd-worker,gl}.js`)
  - *States:* `Disconnected` → `Pairing` → `Paired` ⇄ `InXr(VR | AR)`; `FramePipelineDecoder` (`DecoderIdle` ⇄ `Decoding` → `AwaitingKey`).
  - *Invariants:* Stale sockets/sessions/decoders/worker epochs are ignored via identity & generation checks; reconnect/restart resets sequence counters and bounded maps; frames emit monotonically (*known bugs:* `isArMode` reset on XR end, `XrGlRenderer::dispose()` on exit/disconnect, and worker alpha-error `awaitingOutput` cleanup remain open; see [issues.md](issues.md) `I-15`).
- **SM-19 — Desktop Event Loop & Multi-Tab Manager** (`m4d-app/src/{main,app,app_viewer,app_shell,tabs,tab_ops,tab_lifecycle}.rs`)
  - *States:* `TabContent { Start, ActiveDataset, DormantDataset }`, `TabConfirmModal`, `DuplicateNotice`.
  - *Invariants:* `!tabs.is_empty()` and `active_tab < tabs.len()`; `session.is_some() && renderer.is_some()` iff `tabs[active_tab]` is `ActiveDataset` (never `DormantDataset`); double activation failure falls back to a `Start` tab with error; blocking overlays isolate viewer UI, shortcuts, and VR entry; `0×0` minimized windows skip swapchain reconfigure/render and preserve saved window size; `Mailbox` immediate redraws fire only on `wait.is_zero()` while playback, motion settle, track pulse, and background polling use exact or bounded timed waits (16–33 ms).
- **SM-20 — Import Wizard, Async Dialogs, Modals & Viewport Input** (`m4d-app/src/{start_ui,import_state,import_ui,dialogs,modals,app_actions,app_keyboard,app_dialogs,viewer_ui,viewer_input,focus_ui,focus_3d,widgets}.rs`)
  - *States:* `ImportWizardState` (`Configuring` → `Running` → `ReviewWarnings` | `Finished` | `Error`); async `DialogChannel`; drag states.
  - *Invariants:* Wizard catches worker panics, blocks overwriting open tabs, and resets `confirm_overwrite` on destination change; dialogs bind stable IDs; pointer release always clears `is_interacting`, `drag_track_override`, and `draft_bounds`.
