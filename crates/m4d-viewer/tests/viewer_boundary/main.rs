mod focus_and_park;
mod glass_reference;
mod lod_and_sections;
mod morph_jobs;
mod pacing_and_hardswap;
mod packaged_seg;
mod residency;
mod residency_hardening;
mod roi_and_jobs;
mod segmentation;

use m4d_render::{ENTRY_EMPTY, GpuContext, VolumeRenderer};
use std::sync::OnceLock;

static SHARED_GPU: OnceLock<GpuContext> = OnceLock::new();

pub fn shared_gpu() -> &'static GpuContext {
    SHARED_GPU.get_or_init(|| GpuContext::new_headless().expect("headless GPU"))
}

pub fn page_table_lod_counts(renderer: &VolumeRenderer) -> (usize, usize) {
    let mut l0 = 0usize;
    let mut l1 = 0usize;
    for e in renderer.page_table().entries() {
        if e.flags == ENTRY_EMPTY {
            continue;
        }
        match e.lod() {
            0 => l0 += 1,
            1 => l1 += 1,
            _ => {}
        }
    }
    (l0, l1)
}
