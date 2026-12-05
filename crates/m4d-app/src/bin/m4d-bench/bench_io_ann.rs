use crate::stats::{BenchEntry, LatencyStats, entry_matches, print_entry};
use m4d_annotations::{
    BrushParams, BrushShape, ConnectedFillParams, FillCriterion, FillScope, MorphOp,
    MorphologyParams, SegmentationStore, apply_brush_stroke, apply_morphology, connected_fill,
};
use m4d_format::{BRICK_PAYLOAD_VOXELS, BrickKey, PackageReader};
use m4d_packaging::{PackagingConfig, run_packaging};
use m4d_render::{GpuContext, ScalarAtlas};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

static SCRATCH_COUNTER: AtomicU64 = AtomicU64::new(0);

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(tag: &str) -> Self {
        let id = SCRATCH_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("m4d-bench-{tag}-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn bench_packaging(src_tif: &Path, filter: Option<&str>) -> Vec<BenchEntry> {
    let specs: Vec<_> = [("packaging_mode_a", false), ("packaging_mode_b", true)]
        .into_iter()
        .filter(|(name, _)| entry_matches(filter, "packaging", name))
        .collect();
    if specs.is_empty() {
        return Vec::new();
    }
    let dir = ScratchDir::new("pkg");
    let cancel = Arc::new(AtomicBool::new(false));
    let mut out = Vec::new();
    for (label, force_b) in specs {
        let dest = dir.path().join(format!("{label}.m4d"));
        let mut cfg = PackagingConfig::default_for(src_tif.to_path_buf(), dest.clone());
        cfg.force_mode_b = force_b;
        cfg.overwrite = true;
        run_packaging(&cfg, &cancel, None).unwrap();

        let rdr = PackageReader::open(&dest).unwrap();
        let d = rdr.manifest().dimensions_xyz;
        let total_vox = f64::from(d[0])
            * f64::from(d[1])
            * f64::from(d[2])
            * f64::from(rdr.manifest().timepoint_count)
            * (rdr.manifest().channels.len() as f64);
        drop(rdr);

        let mut samples_ms = Vec::with_capacity(3);
        for _ in 0..3 {
            let t0 = Instant::now();
            run_packaging(&cfg, &cancel, None).unwrap();
            samples_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let wall = LatencyStats::from_samples(&samples_ms);
        let mvox_per_s = (total_vox / 1_000_000.0) / (wall.p50_ms / 1000.0).max(1e-6);
        let entry = BenchEntry {
            name: label.to_string(),
            category: "packaging".to_string(),
            unit: "Mvox/s".to_string(),
            lower_is_better: false,
            value: mvox_per_s,
            wall: Some(wall),
            gpu_passes: Vec::new(),
            extra: BTreeMap::new(),
        };
        print_entry(&entry);
        out.push(entry);
    }
    out
}

pub fn bench_brick_io(gpu: &GpuContext, pkg: &Path, filter: Option<&str>) -> Vec<BenchEntry> {
    let run_dec = entry_matches(filter, "io", "brick_zstd_decode");
    let run_up = entry_matches(filter, "io", "gpu_atlas_upload");
    if !run_dec && !run_up {
        return Vec::new();
    }
    let reader = PackageReader::open(pkg).unwrap();
    let manifest = reader.manifest();
    let grid = manifest.levels[0].brick_grid_xyz();
    let mut keys = Vec::new();
    for c in 0..manifest.channels.len() as u32 {
        for bz in 0..grid[2] {
            for by in 0..grid[1] {
                for bx in 0..grid[0] {
                    let k = BrickKey {
                        t: 0,
                        c,
                        lod: 0,
                        bx,
                        by,
                        bz,
                    };
                    let rec = reader.lookup_brick(k).unwrap();
                    if rec.needs_atlas_slot() {
                        keys.push((k, rec.min_val, rec.max_val));
                    }
                }
            }
        }
    }

    let bytes_per_brick = (BRICK_PAYLOAD_VOXELS * manifest.intensity_type.bytes_per_voxel()) as f64;
    let total_mib = (keys.len() as f64) * bytes_per_brick / (1024.0 * 1024.0);
    let mut decoded_bricks = Vec::with_capacity(keys.len());
    for &(k, lo, hi) in &keys {
        if let Some(raw) = reader.read_brick_raw_bytes(k).unwrap() {
            decoded_bricks.push((k, raw.scalar, raw.valid_mask, lo, hi));
        }
    }

    let mut out = Vec::new();
    if run_dec {
        let mut pass_ms = Vec::with_capacity(5);
        for _ in 0..5 {
            let t0 = Instant::now();
            for &(k, _, _) in &keys {
                let _ = reader.read_brick_raw_bytes(k).unwrap();
            }
            pass_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let wall = LatencyStats::from_samples(&pass_ms);
        let p50_secs = (wall.p50_ms / 1000.0).max(1e-6);
        let dec_mib_s = total_mib / p50_secs;
        let mut dec_extra = BTreeMap::new();
        dec_extra.insert("bricks_per_s".to_string(), (keys.len() as f64) / p50_secs);
        let dec_entry = BenchEntry {
            name: "brick_zstd_decode".to_string(),
            category: "io".to_string(),
            unit: "MiB/s".to_string(),
            lower_is_better: false,
            value: dec_mib_s,
            wall: Some(wall),
            gpu_passes: Vec::new(),
            extra: dec_extra,
        };
        print_entry(&dec_entry);
        out.push(dec_entry);
    }

    if run_up {
        {
            let mut warmup_atlas =
                ScalarAtlas::new(gpu, manifest.intensity_type, 256 * 1024 * 1024).unwrap();
            for (k, bytes, mask, lo, hi) in &decoded_bricks {
                warmup_atlas
                    .upload_brick(gpu, *k, bytes, mask.as_deref(), *lo, *hi)
                    .unwrap();
            }
            gpu.wait_idle();
        }
        let mut up_ms = Vec::with_capacity(5);
        for _ in 0..5 {
            let mut atlas =
                ScalarAtlas::new(gpu, manifest.intensity_type, 256 * 1024 * 1024).unwrap();
            let t0 = Instant::now();
            for (k, bytes, mask, lo, hi) in &decoded_bricks {
                atlas
                    .upload_brick(gpu, *k, bytes, mask.as_deref(), *lo, *hi)
                    .unwrap();
            }
            gpu.wait_idle();
            up_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let wall = LatencyStats::from_samples(&up_ms);
        let up_mib_s = total_mib / (wall.p50_ms / 1000.0).max(1e-6);
        let mut up_extra = BTreeMap::new();
        up_extra.insert("bricks".to_string(), decoded_bricks.len() as f64);
        let up_entry = BenchEntry {
            name: "gpu_atlas_upload".to_string(),
            category: "io".to_string(),
            unit: "MiB/s".to_string(),
            lower_is_better: false,
            value: up_mib_s,
            wall: Some(wall),
            gpu_passes: Vec::new(),
            extra: up_extra,
        };
        print_entry(&up_entry);
        out.push(up_entry);
    }
    out
}

pub fn bench_annotations(pkg: &Path, filter: Option<&str>) -> Vec<BenchEntry> {
    let run_brush = entry_matches(filter, "annotations", "ann_brush_3d_r10");
    let run_fill = entry_matches(filter, "annotations", "ann_connected_fill_3d");
    let run_morph = entry_matches(filter, "annotations", "ann_morphology_dilate");
    if !run_brush && !run_fill && !run_morph {
        return Vec::new();
    }

    let dir = ScratchDir::new("ann");
    let reader = PackageReader::open(pkg).unwrap();
    let mut seg = SegmentationStore::open(
        &dir.path().join("bench_seg.sqlite"),
        reader.manifest().dimensions_xyz,
        reader.manifest().levels.clone(),
    )
    .unwrap();
    let ch = seg.create_channel("Bench").unwrap();
    let lbl = seg.allocate_label(ch.id, Some("Cell")).unwrap();
    let mut out = Vec::new();

    if run_brush {
        let stroke = |seg: &mut SegmentationStore, x: f64| {
            apply_brush_stroke(
                seg,
                &BrushParams {
                    channel_id: ch.id,
                    t: 0,
                    label_id: lbl.label_id,
                    shape: BrushShape::Sphere3D,
                    radius_voxels: 10.0,
                    spacing_um: [0.25, 0.25, 0.5],
                    physical_radius: false,
                    only_unlabeled: false,
                    erase_only_label: None,
                },
                &[[x, 112.0, 64.0]],
            )
            .unwrap();
        };
        for i in 0..5 {
            stroke(&mut seg, 70.0 + (i as f64) * 2.0);
        }
        let mut brush_ms = Vec::with_capacity(20);
        for i in 0..20 {
            let f0 = Instant::now();
            stroke(&mut seg, 80.0 + (i as f64) * 3.0);
            brush_ms.push(f0.elapsed().as_secs_f64() * 1000.0);
        }
        let brush_stats = LatencyStats::from_samples(&brush_ms);
        let brush_entry = BenchEntry {
            name: "ann_brush_3d_r10".to_string(),
            category: "annotations".to_string(),
            unit: "ms".to_string(),
            lower_is_better: true,
            value: brush_stats.p50_ms,
            wall: Some(brush_stats),
            gpu_passes: Vec::new(),
            extra: BTreeMap::new(),
        };
        print_entry(&brush_entry);
        out.push(brush_entry);
    }

    let fill_params = ConnectedFillParams {
        seg_channel_id: ch.id,
        source_channel: 0,
        t: 0,
        label_id: 2,
        seed_voxel: [96, 112, 64],
        seed_ray_voxel: None,
        criterion: FillCriterion::Relative {
            percent: 40.0,
            stored_min: 0.0,
            stored_max: 65535.0,
            invert: false,
        },
        max_radius_voxels: Some(24),
        scope: FillScope::Volume3D,
        only_unlabeled: false,
        max_voxels: Some(200_000),
    };

    if run_fill {
        let warm = connected_fill(&mut seg, &reader, &fill_params).unwrap();
        assert!(warm.filled_voxels > 0);
        seg.undo().unwrap();

        let mut fill_ms = Vec::with_capacity(5);
        let mut last_voxels = 0usize;
        for _ in 0..5 {
            let f0 = Instant::now();
            let res = connected_fill(&mut seg, &reader, &fill_params).unwrap();
            fill_ms.push(f0.elapsed().as_secs_f64() * 1000.0);
            last_voxels = res.filled_voxels;
            seg.undo().unwrap();
        }
        let wall = LatencyStats::from_samples(&fill_ms);
        let mut fill_extra = BTreeMap::new();
        fill_extra.insert("voxels".to_string(), last_voxels as f64);
        let fill_entry = BenchEntry {
            name: "ann_connected_fill_3d".to_string(),
            category: "annotations".to_string(),
            unit: "ms".to_string(),
            lower_is_better: true,
            value: wall.p50_ms,
            wall: Some(wall),
            gpu_passes: Vec::new(),
            extra: fill_extra,
        };
        print_entry(&fill_entry);
        out.push(fill_entry);
    }

    if run_morph {
        let seed_fill = connected_fill(&mut seg, &reader, &fill_params).unwrap();
        assert!(seed_fill.filled_voxels > 0);
        let morph_params = MorphologyParams {
            channel_id: ch.id,
            t: 0,
            target_label: 2,
            op: MorphOp::Dilate,
            radius: 2.0,
            physical_radius: false,
            spacing_um: [0.25, 0.25, 0.5],
            overwrite_others: true,
        };
        apply_morphology(&mut seg, &morph_params).unwrap();
        seg.undo().unwrap();

        let mut morph_ms = Vec::with_capacity(5);
        for _ in 0..5 {
            let f0 = Instant::now();
            apply_morphology(&mut seg, &morph_params).unwrap();
            morph_ms.push(f0.elapsed().as_secs_f64() * 1000.0);
            seg.undo().unwrap();
        }
        let wall = LatencyStats::from_samples(&morph_ms);
        let morph_entry = BenchEntry {
            name: "ann_morphology_dilate".to_string(),
            category: "annotations".to_string(),
            unit: "ms".to_string(),
            lower_is_better: true,
            value: wall.p50_ms,
            wall: Some(wall),
            gpu_passes: Vec::new(),
            extra: BTreeMap::new(),
        };
        print_entry(&morph_entry);
        out.push(morph_entry);
    }
    out
}
