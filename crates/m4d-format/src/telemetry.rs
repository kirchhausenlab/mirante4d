use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use sysinfo::{
    CpuRefreshKind, Gpu, Gpus, MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate,
    RefreshKind, System, get_current_pid,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuMemoryInfo {
    pub total_bytes: u64,
    pub used_bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SystemTelemetry {
    pub system_ram_total_bytes: u64,
    pub system_ram_available_bytes: u64,
    pub system_ram_used_bytes: u64,
    pub app_ram_rss_bytes: u64,
    pub system_cpu_percent: f32,
    pub app_cpu_percent: f32,
    pub cpu_core_count: u32,
    pub gpu_vram_total_bytes: Option<u64>,
    pub gpu_vram_used_bytes: Option<u64>,
    pub gpu_utilization_percent: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct GpuAdapterMatch {
    pub adapter_name: String,
    pub vendor_id: u32,
}

impl GpuAdapterMatch {
    pub fn new(adapter_name: impl Into<String>, vendor_id: u32) -> Self {
        Self {
            adapter_name: adapter_name.into(),
            vendor_id,
        }
    }
}

pub fn probe_gpu_memory(adapter_name: &str, vendor_id: u32) -> Option<GpuMemoryInfo> {
    let gpus = Gpus::new_with_refreshed_list().ok()?;
    let matcher = GpuAdapterMatch::new(adapter_name, vendor_id);
    let gpu = select_matching_gpu(&gpus, &matcher)?;
    let total_bytes = gpu.total_memory().filter(|&v| v > 0)?;
    Some(GpuMemoryInfo {
        total_bytes,
        used_bytes: gpu.used_memory(),
    })
}

pub struct TelemetryMonitor {
    snapshot: Arc<Mutex<SystemTelemetry>>,
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    wake: Arc<(Mutex<u64>, Condvar)>,
    worker: Option<JoinHandle<()>>,
}

impl TelemetryMonitor {
    pub fn new(adapter: GpuAdapterMatch) -> Self {
        let snapshot = Arc::new(Mutex::new(SystemTelemetry::default()));
        let active = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let wake = Arc::new((Mutex::new(0u64), Condvar::new()));

        let snap_bg = Arc::clone(&snapshot);
        let active_bg = Arc::clone(&active);
        let stop_bg = Arc::clone(&stop);
        let wake_bg = Arc::clone(&wake);

        let worker = thread::Builder::new()
            .name("m4d-telemetry".to_string())
            .spawn(move || {
                run_telemetry_loop(adapter, snap_bg, active_bg, stop_bg, wake_bg);
            })
            .ok();

        Self {
            snapshot,
            active,
            stop,
            wake,
            worker,
        }
    }

    pub fn set_active(&self, enabled: bool) {
        let prev = self.active.swap(enabled, Ordering::AcqRel);
        if enabled && !prev {
            let (lock, cv) = &*self.wake;
            if let Ok(mut seq) = lock.lock() {
                *seq = seq.wrapping_add(1);
                cv.notify_one();
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> SystemTelemetry {
        self.snapshot.lock().map(|s| *s).unwrap_or_default()
    }
}

impl Drop for TelemetryMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.active.store(false, Ordering::Release);
        let (lock, cv) = &*self.wake;
        if let Ok(mut seq) = lock.lock() {
            *seq = seq.wrapping_add(1);
            cv.notify_one();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_telemetry_loop(
    adapter: GpuAdapterMatch,
    snapshot: Arc<Mutex<SystemTelemetry>>,
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    wake: Arc<(Mutex<u64>, Condvar)>,
) {
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_memory(MemoryRefreshKind::everything())
            .with_cpu(CpuRefreshKind::everything()),
    )
    .ok();
    let mut gpus = Gpus::new().ok();
    let self_pid = get_current_pid().ok();

    let (lock, cv) = &*wake;
    let mut seen_seq = 0u64;

    loop {
        if stop.load(Ordering::Acquire) {
            break;
        }
        if !active.load(Ordering::Acquire) {
            if let Ok(mut guard) = lock.lock() {
                while !stop.load(Ordering::Acquire)
                    && !active.load(Ordering::Acquire)
                    && *guard == seen_seq
                {
                    guard = match cv.wait(guard) {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                }
                seen_seq = *guard;
            }
            continue;
        }

        let sample = collect_sample(sys.as_mut(), gpus.as_mut(), self_pid, &adapter);
        if let Ok(mut slot) = snapshot.lock() {
            *slot = sample;
        }

        if let Ok(mut guard) = lock.lock() {
            if !stop.load(Ordering::Acquire) && active.load(Ordering::Acquire) && *guard == seen_seq
            {
                let (new_guard, _) = match cv.wait_timeout(guard, Duration::from_secs(1)) {
                    Ok(pair) => pair,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard = new_guard;
            }
            seen_seq = *guard;
        }
    }
}

fn collect_sample(
    sys: Option<&mut System>,
    gpus: Option<&mut Gpus>,
    self_pid: Option<Pid>,
    adapter: &GpuAdapterMatch,
) -> SystemTelemetry {
    let mut out = SystemTelemetry::default();

    if let Some(s) = sys {
        s.refresh_memory();
        s.refresh_cpu_usage();
        let total = s.total_memory();
        let avail = s.available_memory();
        #[cfg(target_os = "linux")]
        let (total, avail) = if let Some(cg) = crate::os::linux_cgroup_memory_limits() {
            (total.min(cg.limit_bytes), avail.min(cg.available_bytes))
        } else {
            (total, avail)
        };
        let avail = avail.min(total);
        out.system_ram_total_bytes = total;
        out.system_ram_available_bytes = avail;
        out.system_ram_used_bytes = total.saturating_sub(avail);

        let core_count = s.cpus().len().max(1) as u32;
        out.cpu_core_count = core_count;
        out.system_cpu_percent = s.global_cpu_usage().clamp(0.0, 100.0);

        if let Some(pid) = self_pid {
            let pids = [pid];
            s.refresh_processes_specifics(
                ProcessesToUpdate::Some(&pids),
                false,
                ProcessRefreshKind::nothing().with_memory().with_cpu(),
            );
            if let Some(proc_info) = s.process(pid) {
                out.app_ram_rss_bytes = proc_info.memory();
                out.app_cpu_percent =
                    (proc_info.cpu_usage() / (core_count as f32)).clamp(0.0, 100.0);
            }
        }
    }

    if let Some(g) = gpus {
        g.refresh(false);
        if let Some(matched) = select_matching_gpu(g, adapter) {
            out.gpu_vram_total_bytes = matched.total_memory().filter(|&v| v > 0);
            out.gpu_vram_used_bytes = matched.used_memory();
            out.gpu_utilization_percent = matched.usage().map(|u| u.clamp(0.0, 100.0));
        }
    }

    out
}

fn select_matching_gpu<'a>(gpus: &'a [Gpu], adapter: &GpuAdapterMatch) -> Option<&'a Gpu> {
    if gpus.is_empty() {
        return None;
    }
    let target_name = adapter.adapter_name.to_ascii_lowercase();
    let vendor_hint = vendor_keyword(adapter.vendor_id);

    let mut best_score = i32::MIN;
    let mut best_gpu: Option<&Gpu> = None;

    for gpu in gpus {
        let mut score = 0i32;
        if let Some(model) = gpu.model() {
            let m = model.trim().to_ascii_lowercase();
            if !m.is_empty() && !target_name.is_empty() {
                if target_name.contains(&m) || m.contains(&target_name) {
                    score += 100;
                } else {
                    let overlap = token_overlap_score(&target_name, &m);
                    score += overlap * 10;
                }
            }
        }
        if let (Some(hint), Some(v)) = (vendor_hint, gpu.vendor())
            && v.to_ascii_lowercase().contains(hint)
        {
            score += 40;
        }
        if gpu.total_memory().is_some_and(|v| v > 0) {
            score += 5;
        }
        if score > best_score {
            best_score = score;
            best_gpu = Some(gpu);
        }
    }

    best_gpu.or_else(|| gpus.first())
}

fn vendor_keyword(vendor_id: u32) -> Option<&'static str> {
    match vendor_id {
        0x10DE => Some("nvidia"),
        0x1002 | 0x1022 => Some("amd"),
        0x8086 => Some("intel"),
        0x106B => Some("apple"),
        _ => None,
    }
}

fn token_overlap_score(a: &str, b: &str) -> i32 {
    let mut hits = 0i32;
    for tok in b.split(|c: char| !c.is_ascii_alphanumeric()) {
        if tok.len() >= 3 && a.contains(tok) {
            hits += 1;
        }
    }
    hits
}
