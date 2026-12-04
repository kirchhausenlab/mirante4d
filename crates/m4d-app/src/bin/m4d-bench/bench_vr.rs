use crate::bench_render::{summarize_gpu_passes, warmup_gpu_loop};
use crate::stats::{BenchEntry, LatencyStats, entry_matches, print_entry};
use glam::{DQuat, DVec3};
use m4d_format::dataset_physical_extent;
use m4d_render::{
    CameraView, FoveationParams, GpuContext, GpuPassTimer, Nv12OutputBuffer, OffscreenTarget,
    Projection, R8AlphaPackPass, RgbaToNv12Pass, VolumeRenderArgs, VolumeRenderer,
};
use m4d_video_enc::{EncoderConfig, LosslessEncoder, VideoCodec};
use m4d_viewer::{MemoryBudgets, StereoResidencyInput, ViewerSession};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

pub fn bench_vr_stereo(
    gpu: &GpuContext,
    pkg: &Path,
    eye_size: u32,
    foveated: bool,
    filter: Option<&str>,
) -> Vec<BenchEntry> {
    let aligned = ((eye_size.clamp(256, 2048)) / 16) * 16;
    let fov_lbl = if foveated { "fov_strong" } else { "fov_off" };
    let bench_name = format!("vr_stereo_{aligned}_{fov_lbl}");
    if !entry_matches(filter, "vr_stereo", &bench_name) {
        return Vec::new();
    }

    let budgets = MemoryBudgets::auto_detect();
    let mut session = ViewerSession::open(pkg, budgets).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let left_t = OffscreenTarget::new_with_options(gpu, aligned, aligned, true, false).unwrap();
    let right_t = OffscreenTarget::new_with_options(gpu, aligned, aligned, true, false).unwrap();
    let nv12_pass = RgbaToNv12Pass::new(gpu);
    let nv12_buf = Nv12OutputBuffer::new(gpu, aligned * 2, aligned);
    let r8_pass = R8AlphaPackPass::new(gpu);
    let r8_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("bench-r8"),
        size: R8AlphaPackPass::byte_size(aligned * 2, aligned),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });

    let extent = dataset_physical_extent(session.manifest());
    let center = extent * 0.5;
    let max_dim = extent.x.max(extent.y).max(extent.z).max(1.0);
    let ipd_world = max_dim * 0.08;
    let overscan = if foveated { 1.18 } else { 1.0 };

    let make_eyes = |yaw: f64| -> [CameraView; 2] {
        let q = DQuat::from_rotation_y(yaw);
        let right_v = q * DVec3::X;
        let back_v = q * DVec3::Z;
        let head = center + back_v * (max_dim * 1.15);
        [
            CameraView {
                eye_world: head - right_v * (ipd_world * 0.5),
                orientation: q,
                projection: Projection::Frustum {
                    tan_left: -overscan,
                    tan_right: 0.85 * overscan,
                    tan_bottom: -0.95 * overscan,
                    tan_top: 0.95 * overscan,
                },
                viewport: [aligned, aligned],
                near: (max_dim * 0.01).max(1e-6),
                far: max_dim * 20.0,
            },
            CameraView {
                eye_world: head + right_v * (ipd_world * 0.5),
                orientation: q,
                projection: Projection::Frustum {
                    tan_left: -0.85 * overscan,
                    tan_right: overscan,
                    tan_bottom: -0.95 * overscan,
                    tan_top: 0.95 * overscan,
                },
                viewport: [aligned, aligned],
                near: (max_dim * 0.01).max(1e-6),
                far: max_dim * 20.0,
            },
        ]
    };

    let init_eyes = make_eyes(0.0);
    let mut vol_lod = 0u32;
    for _ in 0..400 {
        let rep = session.step_stereo_residency(
            gpu,
            &mut renderer,
            &StereoResidencyInput {
                eye_views: [&init_eyes[0], &init_eyes[1]],
                vr_slice_plane: None,
                defer_tail_upload: false,
                now: Instant::now(),
                upload_budget: Duration::from_millis(20),
            },
        );
        vol_lod = rep.volume_lod;
        if !rep.has_pending_work && rep.resident_volume_lod.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    gpu.wait_idle();

    let mut params = session.state().volume_params;
    params.foveation = FoveationParams {
        strength: if foveated { 3.0 } else { 0.0 },
        center_ndc: [0.0, 0.0],
    };
    params.passthrough_alpha = true;
    let ch_count = session.state().channels.len() as u32;
    let mut timer = GpuPassTimer::new(gpu, 12);

    let run_stereo_frame =
        |yaw: f64, timer: &mut Option<GpuPassTimer>| -> Vec<(&'static str, f64)> {
            let eyes = make_eyes(yaw);
            if let Some(t) = timer.as_mut() {
                t.reset();
            }
            for (v, t) in [(&eyes[0], &left_t), (&eyes[1], &right_t)] {
                renderer.render_volume_profiled(
                    gpu,
                    &VolumeRenderArgs {
                        manifest: session.manifest(),
                        view: v,
                        lod: vol_lod,
                        channel_count: ch_count,
                        params: &params,
                        extra_lines: &[],
                        opaque_triangles: &[],
                        track_spheres: &[],
                        slice_planes_3d: &[],
                        hover: None,
                    },
                    t,
                    timer.as_mut(),
                );
            }
            nv12_pass.submit_stereo_sbs_profiled(
                gpu,
                left_t.color_view(),
                right_t.color_view(),
                [aligned, aligned],
                &nv12_buf,
                timer.as_mut(),
            );
            let mut r8_enc = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
            r8_pass.encode_stereo_sbs_profiled(
                gpu,
                &mut r8_enc,
                (left_t.color_view(), right_t.color_view()),
                [aligned, aligned],
                &r8_buf,
                timer.as_mut(),
            );
            gpu.queue.submit(Some(r8_enc.finish()));
            if let Some(t) = timer.as_mut() {
                t.resolve_and_read(gpu).unwrap()
            } else {
                gpu.wait_idle();
                Vec::new()
            }
        };

    warmup_gpu_loop(30, Duration::from_millis(200), 120, |i| {
        let _ = run_stereo_frame((i as f64) * 0.03, &mut timer);
    });

    let mut wall_ms = Vec::with_capacity(60);
    let mut gpu_total_ms = Vec::with_capacity(60);
    let mut gpu_buckets: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
    for i in 0..60 {
        let f0 = Instant::now();
        let timings = run_stereo_frame((i as f64) * 0.03, &mut timer);
        wall_ms.push(f0.elapsed().as_secs_f64() * 1000.0);
        if !timings.is_empty() {
            let mut frame_total = 0.0;
            let mut frame_sums: BTreeMap<&'static str, f64> = BTreeMap::new();
            for (lbl, ms) in timings {
                frame_total += ms;
                *frame_sums.entry(lbl).or_default() += ms;
            }
            gpu_total_ms.push(frame_total);
            for (lbl, ms) in frame_sums {
                gpu_buckets.entry(lbl).or_default().push(ms);
            }
        }
    }

    let enc = LosslessEncoder::new(EncoderConfig {
        width: aligned * 2,
        height: aligned,
        fps: 72,
        bitrate_bps: 35_000_000,
        codec: VideoCodec::LosslessZstd,
        zstd_level: 1,
    })
    .unwrap();
    let left_rgba = left_t.read_rgba8(gpu).unwrap();
    let right_rgba = right_t.read_rgba8(gpu).unwrap();
    let row_bytes = (aligned as usize) * 4;
    let mut sbs_rgba = Vec::with_capacity(row_bytes * 2 * (aligned as usize));
    for y in 0..aligned as usize {
        let off = y * row_bytes;
        sbs_rgba.extend_from_slice(&left_rgba[off..off + row_bytes]);
        sbs_rgba.extend_from_slice(&right_rgba[off..off + row_bytes]);
    }
    for _ in 0..5 {
        let _ = enc.encode_rgba8(&sbs_rgba, aligned * 2, aligned).unwrap();
    }
    let mut enc_ms = Vec::with_capacity(20);
    for _ in 0..20 {
        let e0 = Instant::now();
        let _ = enc.encode_rgba8(&sbs_rgba, aligned * 2, aligned).unwrap();
        enc_ms.push(e0.elapsed().as_secs_f64() * 1000.0);
    }
    let enc_stats = LatencyStats::from_samples(&enc_ms);
    session.close_clean();

    let wall = LatencyStats::from_samples(&wall_ms);
    let gpu_passes = summarize_gpu_passes(gpu_buckets);
    let primary_ms = if !gpu_total_ms.is_empty() {
        LatencyStats::from_samples(&gpu_total_ms).p50_ms
    } else {
        wall.p50_ms
    };
    let mut extra = BTreeMap::new();
    extra.insert("lod".to_string(), f64::from(vol_lod));
    extra.insert("zstd_rgba_p50_ms".to_string(), enc_stats.p50_ms);
    let entry = BenchEntry {
        name: bench_name,
        category: "vr_stereo".to_string(),
        unit: "ms".to_string(),
        lower_is_better: true,
        value: primary_ms,
        wall: Some(wall),
        gpu_passes,
        extra,
    };
    print_entry(&entry);
    vec![entry]
}
