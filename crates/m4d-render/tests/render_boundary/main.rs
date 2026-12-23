mod atlas_lifecycle;
mod background_mask;
mod cache_and_readback;
mod clip_and_focus;
mod goldens;
mod pipelines;
mod precision_and_atlas;
mod readback_atlas_picking;
mod shader_hardening;
mod stereo_foveation;

use m4d_format::{BrickKey, PackageReader};
use m4d_render::{
    ENTRY_CONSTANT, ENTRY_RESIDENT, ENTRY_RESIDENT_MASKED, ENTRY_VOID, GpuContext, PageTableEntry,
    VolumeRenderer,
};
use std::sync::OnceLock;

static SHARED_GPU: OnceLock<GpuContext> = OnceLock::new();

pub fn shared_gpu() -> &'static GpuContext {
    SHARED_GPU.get_or_init(|| GpuContext::new_headless().expect("headless GPU"))
}

pub fn upload_l0_bricks(gpu: &GpuContext, reader: &PackageReader, renderer: &mut VolumeRenderer) {
    let manifest = reader.manifest();
    let grid = manifest.levels[0].brick_grid_xyz();
    let mut entries = Vec::new();
    for c in 0..manifest.channels.len() as u32 {
        for bz in 0..grid[2] {
            for by in 0..grid[1] {
                for bx in 0..grid[0] {
                    let key = BrickKey {
                        t: 0,
                        c,
                        lod: 0,
                        bx,
                        by,
                        bz,
                    };
                    let rec = reader.lookup_brick(key).unwrap();
                    if rec.is_void() {
                        entries.push(PageTableEntry {
                            bx,
                            by,
                            bz,
                            channel_lod: PageTableEntry::pack_channel_lod(c, 0),
                            page_slot: 0,
                            min_max: 0,
                            flags: ENTRY_VOID,
                            _pad: 0,
                        });
                    } else if rec.is_constant() {
                        entries.push(PageTableEntry {
                            bx,
                            by,
                            bz,
                            channel_lod: PageTableEntry::pack_channel_lod(c, 0),
                            page_slot: 0,
                            min_max: PageTableEntry::pack_min_max(rec.min_val, rec.min_val),
                            flags: ENTRY_CONSTANT,
                            _pad: 0,
                        });
                    } else if let Some(raw) = reader.read_brick_raw_bytes(key).unwrap() {
                        let slot = renderer
                            .atlas_mut()
                            .upload_brick(
                                gpu,
                                key,
                                &raw.scalar,
                                raw.valid_mask.as_deref(),
                                rec.min_val,
                                rec.max_val,
                            )
                            .unwrap();
                        entries.push(PageTableEntry {
                            bx,
                            by,
                            bz,
                            channel_lod: PageTableEntry::pack_channel_lod(c, 0),
                            page_slot: PageTableEntry::pack_page_slot(slot.page, slot.local_slot),
                            min_max: PageTableEntry::pack_min_max(rec.min_val, rec.max_val),
                            flags: if raw.valid_mask.is_some() {
                                ENTRY_RESIDENT_MASKED
                            } else {
                                ENTRY_RESIDENT
                            },
                            _pad: 0,
                        });
                    }
                }
            }
        }
    }
    renderer.update_page_table(gpu, &entries);
}
