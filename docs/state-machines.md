# State Machines & Concurrency Invariants

Concise reference of explicit and implicit state machines across Mirante4D's eight Rust crates and embedded WebXR JavaScript receiver. Current open defects are tracked in [docs/issues.md](issues.md).

## Thread Ownership & IPC

| Thread / Context | Owned State Machines | Synchronization / IPC |
| --- | --- | --- |
| **Desktop Main Thread** | SM-05..10, SM-12..15, SM-17, SM-19..20 | Single-threaded owner of `wgpu::Device`/`Queue`, `egui`, `ViewerSession`, `VrController`; woken via `EventLoopProxy<UserEvent>` (`Vr`, `Dialog`, `Background`) |
| **Brick Decode Pool** (`1..=8` threads) | SM-11 (`BrickCache` workers) | `crossbeam-channel` `req_tx`/`res_rx`, `Arc<AtomicU64>` generation, coalesced `Background` wakeup (`AtomicBool` + callback, 16 ms fallback poll), `Arc<PackageReader>` (`Mutex<FdCache>`, `Mutex<BlockCache>`) |
| **Packaging & Dataset Save Workers** (1 per active import/copy) | SM-01 (`PackageWriter`), SM-03 (`run_packaging`), `RunningDatasetSave` | `Arc<AtomicBool>` cancel, `progress_rx`/`done_rx`, `Background` completion wakeup (33 ms fallback poll), Rayon pools |
| **Seg Job Worker** (1 per active fill/morph) | SM-14 (`PendingSegJob`) | `Arc<AtomicBool>` cancel, `Arc<AtomicUsize>` progress, `mpsc` result, `Background` completion wakeup (33 ms fallback poll) |
| **Native File Dialog Threads** | SM-20 (`NativeDialogProvider`) | `DialogChannel { tx, rx }` + optional wakeup callback |
| **Telemetry Thread** (1 OS thread) | SM-04 (`TelemetryMonitor`) | `AtomicBool` `active`/`stop`, `Arc<(Mutex<u64>, Condvar)>`, `Mutex<SystemTelemetry>` |
| **LAN VR Threads** (1 accept + `<= 16` conns, `<= 8` pre-auth / `<= 6` per IP, `<= 4` unauth WS / `<= 2` per IP) | SM-16 (`LanServer` + per-WS sessions) | `SessionSlot { next_gen, current: Option<ActiveSession { generation, stop, out_tx, ctrl_tx, overlay_slot }> }` paired with `ServerShared::active_gen: Arc<AtomicU32>` (updated under `session_slot`), `shutdown`, `InboundQueue` (lossless control pruned on takeover + coalesced `PoseInput`/`FrameAck`), `PinThrottle`, `ConnLimiter` (pre-auth & unauth WS), bounded(8) `out_tx`, dedicated `ctrl_tx`, 1-slot `overlay_slot` |
| **Headset Browser + Web Worker** | SM-18 (`app.js`, `FramePipelineDecoder`, `XrGlRenderer`, `zstd-worker.js`) | `wss://` binary protocol, WebCodecs `VideoDecoder` callbacks, `Worker.postMessage` |

---

## State Machine Catalog

### Format, Packaging & Telemetry

- **SM-01 — `PackageWriter` & Atomic Publish** (`m4d-format/src/{package_writer,os}.rs`)
  - *States:* `StagingIdle` → `WritingShard` ⇄ `RollingShard` → `Finalizing` → `Published` | `Poisoned` | `AbortedDrop`.
  - *Invariants:* `BrickRecord` offsets match flushed/fsynced shard bytes; partial write/flush/sync errors discard dirty `BufWriter` buffers via `into_parts()` and latch `poisoned` (blocking further writes/flushes/publish); `finish(overwrite=false)` refuses existing paths; `finish(overwrite=true)` uses backup-and-rollback rename; `Drop` discards unflushed buffers and cleans up `temp_dir`.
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
  - *Invariants:* L0 and coarse LODs commit in one SQLite transaction; undo/redo stacks mutate only after commit; channel/label deletes purge stale undo entries and monotonic IDs prevent reuse collisions; `read_only` channels block edits/undo, and `locked` labels block brush/fill/morphology/`delete_label`/`clear_label_at_t`/undo.
- **SM-07 — `TracksStore`** (`m4d-annotations/src/{tracks,tracks_io,tracks_csv,seg_to_tracks}.rs`)
  - *States:* `Clean` ⇄ `Dirty` with 50-step `TrackUndoOp` stack.
  - *Invariants:* Referential and acyclic `parent_id` integrity; atomic transactional imports preserving forward-referenced lineage without corrupting existing undo history; channel clears/deletes purge stale undo entries; `locked` tracks block point edits, `delete_track`, and `undo`/`redo` affecting locked tracks or locked children; toggling `visible`/`locked` alone does not push undo or clear redo.

### Rendering & Video Encoding

- **SM-08 — `VolumeRenderer`, Atlases, `MaskPool` & `RenderCache`** (`m4d-render/src/{renderer,atlas,page_table,mask_pool,label_atlas,brick_dir,render_volume}.rs`)
  - *States:* Dynamic paged `ScalarAtlas` (`<= 8` pages) + `MaskPool`, `LabelAtlas` (`<= 4` pages), `GpuPageTable`, visible-channel packed `channels-ssbo` + `DirectBrickDir` (`<= 16` visible 3D slots, unlimited 2D channels), cached bind groups (`RenderCache`).
  - *Invariants:* `resize_atlas_budget` and `clear` invalidate `page_table`, `DirectBrickDir`, and `MaskPool` headers; `DirectBrickDir` indexes packed visible `dir_slot` (`< scalar_dir_origin.w`) while `GpuPageTable` keys on real `channel_index`; `LabelAtlas` compacts stale LRU entries and falls back to eviction on page OOM; `RenderCache` evicts destroyed `OffscreenTarget`s.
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
  - *Invariants:* Pinning and uploads respect `atlas_capacity` without evicting live published bricks; `FrameBrickPlan::signature_hash` covers all slice/volume bricks; slice fallback requires spatial coverage; `HardSwap` retains `update_page_table(gpu, &[])` to prevent brick aliasing while desktop `published_panel_targets` (`OffscreenTarget::unique_id`) and VR `StereoResidencyReport::has_published` hold already-published pixels until the new target publishes (never holding across resize, layout change, tab switch, or VR reconnect; `app_viewer.rs` freezes `vol3d_interactive` switching and `session_render.rs` skips held `slice_planes_for_3d` attachments while unpublished); `next_ready` requires `already_at_target && current_published_at_target` (preventing same-tick frame skipping), `last_settled` caches only when `!page_table_rebuilt && !more_gpu_work_ready && (!is_playing || (horizon_ready && already_at_target))`, and `more_gpu_work_ready` / post-advance horizon checks drive immediate continuation for RAM-cached unstaged GPU horizon bricks without spinning.
- **SM-13 — `PlaybackController`** (`m4d-viewer/src/playback.rs`)
  - *States:* `Stopped` → `Preparing` → `Advancing` ⇄ `Delayed` → `Stopped`.
  - *Invariants:* `timepoint_count <= 1` or zero visible intensity channels stays `Stopped`; `reprepare()` triggers only on `play()`, manual timepoint seek, direction/preference/cache-ahead changes, and RAM/VRAM budget changes (camera/slice/layout navigation stays smooth via `next_ready` readiness gating); Cadence playback shares a single byte-aware per-frame brick cap (`240` U8 / `160` U16, bounded by VRAM horizon share) across 2D and 3D with coarsest-3D (`max_lod`) reservation, 2D-first allocation, and 3D leftovers; `next_frame_wait()` returns exact remaining durations (including `Duration::ZERO` when due).
- **SM-14 — `ViewerSession` Lifecycle, Active Stroke & Async Seg Jobs** (`m4d-viewer/src/{session,session_lifecycle,annotations,annotations_edit,annotations_jobs,annotations_gpu,seg_stroke}.rs`)
  - *States:* `ViewerSession` ⇄ `ParkedSession` → `Closed`; `active_stroke: Idle | Active`; `pending_job: Idle | Fill | Morph`.
  - *Invariants:* `resume` validates `package_identifier` and reconciles dimensions/channels; destructive mutations and VR transitions cancel or commit strokes/jobs cleanly (timepoint changes are gated only on `has_active_seg_stroke()` while jobs commit to captured `params.t`); full label resync preserves active stroke previews across all LODs; `finish_seg_stroke` sets `full_sync_needed = true` on SQLite commit failure so preview voxels are cleared on next sync; centralized `undo_tracks`/`redo_tracks` block during active drags and reconcile `active_track_id`/`hovered_track_id`/`drag_track_override`.
- **SM-15 — `ViewerState` Reducer** (`m4d-viewer/src/{state,commands,commands_params,focus,camera_state}.rs`)
  - *States:* `FocusRoiState` (`None` → `EditingEmpty` → `BoxDefined` → `Active` ⇄ `ActiveDraft`), `MeasurementState`, `LayoutMode`, 3D motion settle timer.
  - *Invariants:* `focus_roi.editing` and `measurement.active` are mutually exclusive; leaving editing commits/clears `draft_bounds`; `active_panel` is always visible in `layout`; slice cursor moves dirty `Volume3D`.

### VR Host, WebXR Receiver & Desktop Shell

- **SM-16 — `LanServer` & `CreditPipeline`** (`m4d-vr/src/lan/{server,ws_session,security,pipeline,tls,protocol,protocol_codec}.rs`, `m4d-vr/src/backend.rs`)
  - *States:* `Listening` → `PreAuth (<= 8 total / <= 6 per IP, 8192 B head cap)` → `WsUnpaired (5s timeout, <= 4 total / <= 2 per IP)` → `WsPaired(gen)` → `Closed`; `CreditPipeline` (`<= 2` stereo frames, `<= 1` menu frame, `1500 ms` watchdog).
  - *Invariants:* `WebSocketConfig` enforces `4096 B` max message/frame/read buffer; per-IP exponential PIN backoff (`500 ms..30 s`, max 256 IPs, no thread sleep, no global lockout); takeover atomically swaps `SessionSlot` and updates `ServerShared::active_gen` under `session_slot`; `ws_session` sends at most 1 item per iteration from each of `ctrl_rx`, 1-slot latest-wins `overlay_slot`, and `out_rx` (no cross-channel starvation); `InboundQueue` prunes stale `Message`s on `push_paired`, keeps `ClientPaired`/`ClientDisconnected`/`RequestIdr`/`SessionEvent` (`<= 64`) lossless, and coalesces `PoseInput` and `FrameAck` high-water marks; `PoseInput` validates all floats, analog ranges, non-zero head/eye quaternions, and frustum tangents at decode and ingest; TLS SANs include `127.0.0.1`, `::1`, and explicit bind IPs (matching IPv6 family when unspecified) while excluding `fe80::`/rotating IPv6; failed sends release credits and force IDR on dropped video; `shutdown` flushes `CTRL_DISCONNECT`.
- **SM-17 — `VrController`, Rigs, Authoring & Menu** (`m4d-vr/src/{lib,controller_frame,session,stereo,rig,slice,authoring,input}.rs`, `m4d-vr/src/menu/{mod,keyboard}.rs`)
  - *States:* `VrSessionState { Inactive, Pairing, Connecting, Active, Suspended, Fault(String) }`; `VrSliceMode { Off, ClipAndSlice, ClipOnly, SliceOnly }`.
  - *Transitions (`VrSessionState` & `SessionEvent` codes `1..5`):* `Inactive → Pairing` (`start_lan*`); `Pairing → Connecting` (`Paired`, latching `client_supports_ar` and resetting `hw_failed_codecs`); `Connecting → Active` (`Pose` or `SessionEvent 1=VR / 2=AR`); `Active → Suspended` (`SessionEvent 3=Suspend`, halts streaming/authoring); `Suspended → Active` (`SessionEvent 4=Resume`; `1`/`2` update passthrough without leaving `Suspended`); `Active | Suspended → Connecting` (`SessionEvent 5=End`); `Active → Fault(msg)` (encode error; stays latched across `Pose` and `SessionEvent 1..5` until reconnect/disconnect/stop); `Any → Pairing` (`Disconnected`); `Any → Inactive` (`stop`).
  - *Invariants:* Streaming/authoring run only in `Active`; `Fault` does not oscillate back to `Active`; `supports_ar` gates passthrough across host prefs, `SessionEvent(2)`, `PoseInput.mode_ar`, and desktop/VR UI checkboxes; `IDR_REASON_CODEC_FALLBACK` steps down `StereoPipeline` to the next candidate or `LosslessZstd`; `DatasetRig` composes incremental frame-to-frame swing-twist without 180° flips or gimbal lock and re-anchors across `< MIN_GRAB_SPAN_M` crossovers; `VirtualKeyboard` docks in `egui::Panel::bottom` (`default_size(232.0)`) with explicit `scope_id("vr-menu-body")` on `CentralPanel` and an available-height `ScrollArea`; exit/disconnect/suspend/recenter/timepoint-advance cancel active strokes and drags; right-trigger input arbitrates Menu > Grab > Slice > Authoring.
- **SM-18 — WebXR JS Receiver** (`m4d-vr/receiver/{app,decode,zstd-worker,gl}.js`)
  - *States:* `Disconnected` → `Pairing` → `Paired` ⇄ `InXr(VR | AR)`; `FramePipelineDecoder` (`DecoderIdle` ⇄ `Decoding` → `AwaitingKey`).
  - *Invariants:* Stale sockets/sessions/decoders/worker epochs are ignored via identity & generation checks; `decodeServerMessage` bounds-checks all tags and payload lengths; `zstd-worker.js` enforces `MAX_WASM_LEN = 0x7fffffff` and discards trapped WASM instances on exception so subsequent messages re-instantiate cleanly; `detectCaps()` probes H.264 and HEVC L5.2..L4.0 with `prefer-hardware`; `dropSeq` refreshes `awaitingOutput`; 3 consecutive decode/watchdog failures emit unthrottled `IDR_REASON_CODEC_FALLBACK`; AR-capable headsets open `immersive-ar` and toggle opaque/transparent clear color in-place (`REPROJ_FS` writes `alpha = 1.0` on out-of-frustum opaque VR borders; non-AR sessions never call `xrSession.end()` on mode switch); `teardownXrSession()` and `session.onend` reset `isArMode = false` and call `XrGlRenderer::dispose()`.
- **SM-19 — Desktop Event Loop, Multi-Tab Manager & Temporary Packages** (`m4d-app/src/{main,app,app_viewer,app_shell,tabs,tab_ops,tab_lifecycle,temp_save,close_modal}.rs`, `m4d-format/src/temp_package.rs`)
  - *States:* `TabContent { Start, ActiveDataset(temp_guard?), DormantDataset(temp_guard?) }`, mutually exclusive `TabConfirmModal` (including unified `UnsavedWork`), `SaveDatasetModal`, `RunningDatasetSave`, `DuplicateNotice`.
  - *Invariants:* `!tabs.is_empty()` and `active_tab < tabs.len()`; `session.is_some() && renderer.is_some()` iff `tabs[active_tab]` is `ActiveDataset` (never `DormantDataset`); `running_dataset_save` drops before `session` which drops before `tabs` (`TempPackageGuard`) for Windows-safe deletion; native startup sweeps unlocked stale `<scratch>/temp-packages/*` and their orphan annotation sessions; same-FS promotion uses O(1) `try_rename_package_dir` (and live `relocate_package_path` preserving `published_panel_targets`, annotations, and undo/redo), cross-FS uses cancellable `copy_package_dir_atomic` + `rebind_package_path`; double activation failure falls back to a `Start` tab with error; blocking overlays isolate viewer UI, Start/Import drops, shortcuts, and VR entry; `0×0` minimized windows skip swapchain reconfigure/render and preserve saved window size; `Mailbox` immediate redraws fire only on `wait.is_zero()` while playback, motion settle, track pulse, and background polling use exact or bounded timed waits (16–33 ms).
- **SM-20 — Import Wizard, Async Dialogs, Modals & Viewport Input** (`m4d-app/src/{start_ui,import_state,import_ui,import_channels_ui,dialogs,modals,app_actions,app_keyboard,app_dialogs,viewer_ui,viewer_input,focus_ui,focus_3d,widgets}.rs`)
  - *States:* `ImportWizardState` (`DestinationMode { Temporary (default), Saved }`, `Configuring` → `Running` → `ReviewWarnings` | `Finished(auto_open?)` | `Error`); async `DialogChannel`; drag states.
  - *Invariants:* Wizard catches worker panics, accepts single or multi-file/folder channel picks and drag-and-drop (naturally sorted and deduplicated per channel), supports optional dataset/package names with live source-derived placeholders, validates safe single-component package names, binds overwrite confirmation to exact `confirmed_overwrite_path`, blocks overwriting open tabs, auto-opens warning-free temporary packages without recording recents, and joins workers before dropping `TempPackageGuard`; dialogs bind stable IDs/nonces; `TrackTool::Edit` latches the dragged track ID, blocks pan/orbit and `PageUp`/`PageDown` cycling while dragging (even if Ctrl is released mid-drag), commits once on pointer release, and cancels on Escape; pointer release always clears `is_interacting`, `drag_track_override`, `draft_bounds`, and Focus 2D/3D drag temp state (including release over floating panel chrome).
