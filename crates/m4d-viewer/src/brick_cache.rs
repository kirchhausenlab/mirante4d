use crossbeam_channel::{Receiver, Sender, unbounded};
use m4d_format::{BRICK_CORE_DIM, BrickKey, IntensityType, Manifest, PackageReader};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

type WakeupSlot = Arc<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>>;

struct DecodeRequest {
    generation: u64,
    key: BrickKey,
}

pub(crate) enum CachedPayload {
    Void,
    Constant(u16),
    Failed,
    RawBytes {
        scalar: Arc<[u8]>,
        valid_mask: Option<Arc<[u32]>>,
    },
}

enum DecodeOutcome {
    Ok {
        payload: CachedPayload,
        min_val: u16,
        max_val: u16,
        byte_size: usize,
    },
    Failed(String),
}

struct DecodeResult {
    generation: u64,
    key: BrickKey,
    outcome: DecodeOutcome,
}

pub(crate) struct CachedBrick {
    pub(crate) payload: CachedPayload,
    pub(crate) min_val: u16,
    pub(crate) max_val: u16,
    pub(crate) byte_size: usize,
    pub(crate) tick: u64,
}

pub(crate) struct BrickCache {
    reader: Arc<PackageReader>,
    ram_budget_bytes: u64,
    ram_used_bytes: u64,
    cache: HashMap<BrickKey, CachedBrick>,
    lru: VecDeque<(BrickKey, u64)>,
    tick: u64,
    in_flight: HashSet<BrickKey>,
    last_error: Option<String>,
    generation: Arc<AtomicU64>,
    wakeup: WakeupSlot,
    wake_pending: Arc<AtomicBool>,
    req_tx: Option<Sender<DecodeRequest>>,
    res_rx: Receiver<DecodeResult>,
    workers: Vec<JoinHandle<()>>,
}

impl BrickCache {
    pub(crate) fn new(reader: Arc<PackageReader>, ram_budget_bytes: u64) -> Self {
        let worker_count = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 8))
            .unwrap_or(4);
        let (req_tx, req_rx) = unbounded::<DecodeRequest>();
        let (res_tx, res_rx) = unbounded::<DecodeResult>();
        let generation = Arc::new(AtomicU64::new(1));
        let wakeup: WakeupSlot = Arc::new(Mutex::new(None));
        let wake_pending = Arc::new(AtomicBool::new(false));

        let mut workers = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let rx = req_rx.clone();
            let tx = res_tx.clone();
            let rdr = Arc::clone(&reader);
            let epoch = Arc::clone(&generation);
            let wake = Arc::clone(&wakeup);
            let wake_flag = Arc::clone(&wake_pending);
            workers.push(std::thread::spawn(move || {
                while let Ok(req) = rx.recv() {
                    if req.generation < epoch.load(Ordering::Relaxed) {
                        continue;
                    }
                    let outcome = match rdr.lookup_brick(req.key) {
                        Err(err) => DecodeOutcome::Failed(err.to_string()),
                        Ok(rec) if rec.is_void() => DecodeOutcome::Ok {
                            payload: CachedPayload::Void,
                            min_val: 0,
                            max_val: 0,
                            byte_size: 16,
                        },
                        Ok(rec) if rec.is_constant() => {
                            let v = rec.min_val;
                            DecodeOutcome::Ok {
                                payload: CachedPayload::Constant(v),
                                min_val: v,
                                max_val: v,
                                byte_size: 16,
                            }
                        }
                        Ok(rec) => match rdr.read_brick_raw_bytes(req.key) {
                            Ok(Some(raw)) => {
                                let mask_bytes = raw.valid_mask.as_ref().map_or(0, |m| m.len() * 4);
                                let byte_size = raw.scalar.len() + mask_bytes;
                                DecodeOutcome::Ok {
                                    payload: CachedPayload::RawBytes {
                                        scalar: raw.scalar.into(),
                                        valid_mask: raw.valid_mask.map(Into::into),
                                    },
                                    min_val: rec.min_val,
                                    max_val: rec.max_val,
                                    byte_size,
                                }
                            }
                            Ok(None) => DecodeOutcome::Ok {
                                payload: CachedPayload::Void,
                                min_val: 0,
                                max_val: 0,
                                byte_size: 16,
                            },
                            Err(err) => DecodeOutcome::Failed(err.to_string()),
                        },
                    };
                    if tx
                        .send(DecodeResult {
                            generation: req.generation,
                            key: req.key,
                            outcome,
                        })
                        .is_err()
                    {
                        break;
                    }
                    let cb = wake.lock().ok().and_then(|g| g.clone());
                    if let Some(cb) = cb
                        && !wake_flag.swap(true, Ordering::SeqCst)
                    {
                        cb();
                    }
                }
            }));
        }

        Self {
            reader,
            ram_budget_bytes: ram_budget_bytes.max(64 * 1024 * 1024),
            ram_used_bytes: 0,
            cache: HashMap::new(),
            lru: VecDeque::new(),
            tick: 0,
            in_flight: HashSet::new(),
            last_error: None,
            generation,
            wakeup,
            wake_pending,
            req_tx: Some(req_tx),
            res_rx,
            workers,
        }
    }

    pub(crate) fn manifest(&self) -> &Manifest {
        self.reader.manifest()
    }

    pub(crate) fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub(crate) fn is_failed(&self, key: BrickKey) -> bool {
        self.cache
            .get(&key)
            .is_some_and(|c| matches!(c.payload, CachedPayload::Failed))
    }

    pub(crate) fn resize_ram_budget(&mut self, new_ram_bytes: u64, pinned: &HashSet<BrickKey>) {
        self.ram_budget_bytes = new_ram_bytes.max(64 * 1024 * 1024);
        self.evict_ram_to_budget(pinned);
    }

    pub(crate) fn cancel_stale_requests(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.in_flight.clear();
        let mut reclaimed = 0u64;
        self.cache.retain(|_, brick| {
            if matches!(brick.payload, CachedPayload::Failed) {
                reclaimed += brick.byte_size as u64;
                false
            } else {
                true
            }
        });
        self.ram_used_bytes = self.ram_used_bytes.saturating_sub(reclaimed);
    }

    pub(crate) fn set_wakeup(&mut self, wakeup: Option<Arc<dyn Fn() + Send + Sync>>) {
        let installing = wakeup.is_some();
        if let Ok(mut guard) = self.wakeup.lock() {
            *guard = wakeup;
        }
        if installing {
            self.wake_pending.store(false, Ordering::SeqCst);
        }
    }

    pub(crate) fn retry_failed(&mut self) -> Vec<BrickKey> {
        let mut removed = Vec::new();
        let mut reclaimed = 0u64;
        self.cache.retain(|&key, brick| {
            if matches!(brick.payload, CachedPayload::Failed) {
                reclaimed += brick.byte_size as u64;
                removed.push(key);
                false
            } else {
                true
            }
        });
        self.ram_used_bytes = self.ram_used_bytes.saturating_sub(reclaimed);
        self.last_error = None;
        removed
    }

    pub(crate) fn drain_decoded(&mut self) -> usize {
        self.wake_pending.store(false, Ordering::SeqCst);
        let current_epoch = self.generation.load(Ordering::Relaxed);
        let mut count = 0usize;
        while let Ok(res) = self.res_rx.try_recv() {
            match res.outcome {
                DecodeOutcome::Ok {
                    payload,
                    min_val,
                    max_val,
                    byte_size,
                } => {
                    self.in_flight.remove(&res.key);
                    self.insert_cached(res.key, payload, min_val, max_val, byte_size);
                    count += 1;
                }
                DecodeOutcome::Failed(err) => {
                    if res.generation != current_epoch {
                        continue;
                    }
                    self.in_flight.remove(&res.key);
                    self.last_error = Some(err);
                    let already_valid = self
                        .cache
                        .get(&res.key)
                        .is_some_and(|c| !matches!(c.payload, CachedPayload::Failed));
                    if !already_valid {
                        self.insert_cached(res.key, CachedPayload::Failed, 0, 0, 16);
                    }
                    count += 1;
                }
            }
        }
        count
    }

    pub(crate) fn submit_keys(&mut self, keys: &[BrickKey]) {
        let epoch = self.generation.load(Ordering::Relaxed);
        let Some(tx) = self.req_tx.clone() else {
            return;
        };
        for &key in keys {
            if self.cache.contains_key(&key) || self.in_flight.contains(&key) {
                continue;
            }
            match self.reader.lookup_brick(key) {
                Ok(rec) if rec.is_void() => {
                    self.insert_cached(key, CachedPayload::Void, 0, 0, 16);
                    continue;
                }
                Ok(rec) if rec.is_constant() => {
                    let v = rec.min_val;
                    self.insert_cached(key, CachedPayload::Constant(v), v, v, 16);
                    continue;
                }
                Ok(_) => {}
                Err(err) => {
                    self.last_error = Some(err.to_string());
                    self.insert_cached(key, CachedPayload::Failed, 0, 0, 16);
                    continue;
                }
            }
            if self.in_flight.len() < 1024 {
                if tx
                    .send(DecodeRequest {
                        generation: epoch,
                        key,
                    })
                    .is_ok()
                {
                    self.in_flight.insert(key);
                } else {
                    self.last_error = Some("brick decode worker channel closed".into());
                    self.insert_cached(key, CachedPayload::Failed, 0, 0, 16);
                }
            }
        }
    }

    pub(crate) fn get(&self, key: &BrickKey) -> Option<&CachedBrick> {
        self.cache.get(key)
    }

    pub(crate) fn contains(&self, key: BrickKey) -> bool {
        self.cache.contains_key(&key)
    }

    pub(crate) fn in_flight_len(&self) -> usize {
        self.in_flight.len()
    }

    pub(crate) fn ram_used_bytes(&self) -> u64 {
        self.ram_used_bytes
    }

    pub(crate) fn needs_eviction(&self) -> bool {
        self.ram_used_bytes > self.ram_budget_bytes
    }

    pub(crate) fn is_non_constant_key(&self, key: BrickKey) -> bool {
        if let Some(c) = self.cache.get(&key) {
            return matches!(c.payload, CachedPayload::RawBytes { .. });
        }
        self.reader
            .lookup_brick(key)
            .is_ok_and(|rec| rec.needs_atlas_slot())
    }

    pub(crate) fn evict_ram_to_budget(&mut self, pinned: &HashSet<BrickKey>) {
        let mut attempts = self.lru.len();
        while self.ram_used_bytes > self.ram_budget_bytes && attempts > 0 {
            attempts -= 1;
            let Some((key, tick)) = self.lru.pop_front() else {
                break;
            };
            if pinned.contains(&key) {
                self.lru.push_back((key, tick));
                continue;
            }
            let current_tick = self.cache.get(&key).map(|e| e.tick);
            if let Some(ct) = current_tick {
                if ct == tick {
                    if let Some(removed) = self.cache.remove(&key) {
                        self.ram_used_bytes =
                            self.ram_used_bytes.saturating_sub(removed.byte_size as u64);
                    }
                } else {
                    self.lru.push_back((key, ct));
                }
            }
        }
    }

    pub(crate) fn sample_cached_voxel(
        &self,
        t: u32,
        c: u32,
        min_lod: u32,
        full_xyz: [u32; 3],
    ) -> Option<f32> {
        let manifest = self.reader.manifest();
        let is_u16 = manifest.intensity_type == IntensityType::U16;
        for (lod_idx, level) in manifest.levels.iter().enumerate().skip(min_lod as usize) {
            let lvx = (full_xyz[0] / level.scale_xyz[0].max(1))
                .min(level.dimensions_xyz[0].saturating_sub(1));
            let lvy = (full_xyz[1] / level.scale_xyz[1].max(1))
                .min(level.dimensions_xyz[1].saturating_sub(1));
            let lvz = (full_xyz[2] / level.scale_xyz[2].max(1))
                .min(level.dimensions_xyz[2].saturating_sub(1));
            let key = BrickKey {
                t,
                c,
                lod: lod_idx as u32,
                bx: lvx / BRICK_CORE_DIM,
                by: lvy / BRICK_CORE_DIM,
                bz: lvz / BRICK_CORE_DIM,
            };
            let Some(cached) = self.cache.get(&key) else {
                continue;
            };
            match &cached.payload {
                CachedPayload::Void | CachedPayload::Failed => return None,
                CachedPayload::Constant(v) => return Some(f32::from(*v)),
                CachedPayload::RawBytes { scalar, valid_mask } => {
                    let cx = (lvx % BRICK_CORE_DIM) as usize;
                    let cy = (lvy % BRICK_CORE_DIM) as usize;
                    let cz = (lvz % BRICK_CORE_DIM) as usize;
                    if let Some(mask) = valid_mask {
                        let bit = (cz * 64 + cy) * 64 + cx;
                        if (mask[bit >> 5] & (1u32 << (bit & 31))) == 0 {
                            return None;
                        }
                    }
                    let lx = cx + 1;
                    let ly = cy + 1;
                    let lz = cz + 1;
                    let idx = (lz * 66 + ly) * 66 + lx;
                    return Some(if is_u16 {
                        let off = idx * 2;
                        if off + 1 < scalar.len() {
                            f32::from(u16::from_le_bytes([scalar[off], scalar[off + 1]]))
                        } else {
                            0.0
                        }
                    } else if idx < scalar.len() {
                        f32::from(scalar[idx])
                    } else {
                        0.0
                    });
                }
            }
        }
        None
    }

    pub(crate) fn sample_cached_level_voxel(
        &self,
        t: u32,
        c: u32,
        target_lod: u32,
        level_xyz: [u32; 3],
    ) -> Option<f32> {
        let manifest = self.reader.manifest();
        let safe_lod = (target_lod as usize).min(manifest.levels.len().saturating_sub(1));
        let sc = manifest.levels[safe_lod].scale_xyz;
        let dims = manifest.dimensions_xyz;
        let full_xyz = [
            level_xyz[0]
                .saturating_mul(sc[0])
                .min(dims[0].saturating_sub(1)),
            level_xyz[1]
                .saturating_mul(sc[1])
                .min(dims[1].saturating_sub(1)),
            level_xyz[2]
                .saturating_mul(sc[2])
                .min(dims[2].saturating_sub(1)),
        ];
        self.sample_cached_voxel(t, c, safe_lod as u32, full_xyz)
    }

    fn insert_cached(
        &mut self,
        key: BrickKey,
        payload: CachedPayload,
        min_val: u16,
        max_val: u16,
        byte_size: usize,
    ) {
        self.tick = self.tick.wrapping_add(1);
        let tick = self.tick;
        if let Some(prev) = self.cache.insert(
            key,
            CachedBrick {
                payload,
                min_val,
                max_val,
                byte_size,
                tick,
            },
        ) {
            self.ram_used_bytes = self.ram_used_bytes.saturating_sub(prev.byte_size as u64);
        }
        self.ram_used_bytes += byte_size as u64;
        self.lru.push_back((key, tick));
    }
}

impl Drop for BrickCache {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.req_tx.take();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}
