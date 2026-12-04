use crate::stats::{BenchEntry, GpuPassStats, LatencyStats, entry_matches, print_entry};
use glam::{DQuat, DVec3};
use m4d_format::dataset_physical_extent;
use m4d_render::{
    Filtering, GpuContext, GpuPassTimer, OffscreenTarget, RenderMode, SlicePlane, SliceRenderArgs,
    VolumeRenderArgs, VolumeRenderer,
};
use m4d_viewer::{
    LayoutMode, MemoryBudgets, PanelKind, PanelViewports, PlaybackPhase, ViewerCommand,
    ViewerSession,
};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

struct ModeBenchSpec {
    name: &'static str,
    channels: Vec<(usize, bool, RenderMode)>,
    show_seg: bool,
    interactive_75: bool,
}

fn wait_session_settled(
    gpu: &GpuContext,
    session: &mut ViewerSession,
    renderer: &mut VolumeRenderer,
    targets: [&OffscreenTarget; 4],
    vps: PanelViewports,
) -> (f64, u32) {
    let t0 = Instant::now();
    let mut vol_lod = 0u32;
    for _ in 0..800 {
        let rep = session.update_and_render(
            gpu,
            renderer,
            targets,
            vps,
            Instant::now(),
            Duration::from_millis(25),
        );
        vol_lod = rep.volume_lod;
        if rep.residency.missing_active == 0 && rep.residency.in_flight == 0 && !rep.needs_repaint {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    gpu.wait_idle();
    (t0.elapsed().as_secs_f64() * 1000.0, vol_lod)
}

pub fn summarize_gpu_passes(buckets: BTreeMap<&'static str, Vec<f64>>) -> Vec<GpuPassStats> {
    buckets
        .into_iter()
        .map(|(pass, samples)| GpuPassStats {
            pass: pass.to_string(),
            stats: LatencyStats::from_samples(&samples),
        })
        .collect()
}

pub fn warmup_gpu_loop(
    min_frames: usize,
    min_wall: Duration,
    max_frames: usize,
    mut step: impl FnMut(usize),
) {
    let start = Instant::now();
    for i in 0..max_frames {
        step(i);
        if i + 1 >= min_frames && start.elapsed() >= min_wall {
            break;
        }
    }
}

pub fn bench_2d_slices(gpu: &GpuContext, pkg: &Path, filter: Option<&str>) -> Vec<BenchEntry> {
    let run_ortho = entry_matches(filter, "slice_2d", "slice_2d_ortho_960x720");
    let run_oblique = entry_matches(filter, "slice_2d", "slice_2d_oblique_960x720");
    if !run_ortho && !run_oblique {
        return Vec::new();
    }

    let budgets = MemoryBudgets::auto_detect();
    let mut session = ViewerSession::open(pkg, budgets).unwrap();
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    let t_xy = OffscreenTarget::new(gpu, 960, 720, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [960, 720],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [64, 64],
    };
    wait_session_settled(gpu, &mut session, &mut renderer, targets, vps);

    let ext = dataset_physical_extent(session.manifest());
    let ch_count = session.state().channels.len() as u32;
    let ortho_plane = SlicePlane::orthogonal_xy(ext * 0.5, ext.y * 0.5, [960, 720]);
    let rot = DQuat::from_euler(glam::EulerRot::YXZ, 0.55, 0.35, 0.0);
    let oblique_plane = SlicePlane {
        origin_world: ext * 0.5,
        u_axis: rot * DVec3::X,
        v_axis: rot * DVec3::Y,
        half_extent_uv: [ext.x * 0.5, ext.y * 0.5],
        viewport: [960, 720],
    };

    let mut out = Vec::new();
    let mut timer = GpuPassTimer::new(gpu, 8);
    for (name, plane, enabled) in [
        ("slice_2d_ortho_960x720", &ortho_plane, run_ortho),
        ("slice_2d_oblique_960x720", &oblique_plane, run_oblique),
    ] {
        if !enabled {
            continue;
        }
        warmup_gpu_loop(30, Duration::from_millis(350), 300, |_| {
            if let Some(ref mut t) = timer {
                t.reset();
            }
            renderer.render_slice_profiled(
                gpu,
                &SliceRenderArgs {
                    manifest: session.manifest(),
                    plane,
                    lod: 0,
                    channel_count: ch_count,
                    filtering: Filtering::Trilinear,
                    bg_srgb: [0.0, 0.0, 0.0],
                },
                &t_xy,
                timer.as_mut(),
            );
            if let Some(ref mut t) = timer {
                let _ = t.resolve_and_read(gpu).unwrap();
            } else {
                gpu.wait_idle();
            }
        });

        let mut wall_ms = Vec::with_capacity(60);
        let mut gpu_total_ms = Vec::with_capacity(60);
        let mut gpu_buckets: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
        for _ in 0..60 {
            if let Some(ref mut t) = timer {
                t.reset();
            }
            let f0 = Instant::now();
            renderer.render_slice_profiled(
                gpu,
                &SliceRenderArgs {
                    manifest: session.manifest(),
                    plane,
                    lod: 0,
                    channel_count: ch_count,
                    filtering: Filtering::Trilinear,
                    bg_srgb: [0.0, 0.0, 0.0],
                },
                &t_xy,
                timer.as_mut(),
            );
            if let Some(ref mut t) = timer {
                let mut frame_total = 0.0;
                for (lbl, ms) in t.resolve_and_read(gpu).unwrap() {
                    frame_total += ms;
                    gpu_buckets.entry(lbl).or_default().push(ms);
                }
                gpu_total_ms.push(frame_total);
            } else {
                gpu.wait_idle();
            }
            wall_ms.push(f0.elapsed().as_secs_f64() * 1000.0);
        }
        let wall = LatencyStats::from_samples(&wall_ms);
        let gpu_passes = summarize_gpu_passes(gpu_buckets);
        let primary_ms = if !gpu_total_ms.is_empty() {
            LatencyStats::from_samples(&gpu_total_ms).p50_ms
        } else {
            wall.p50_ms
        };
        let entry = BenchEntry {
            name: name.to_string(),
            category: "slice_2d".to_string(),
            unit: "ms".to_string(),
            lower_is_better: true,
            value: primary_ms,
            wall: Some(wall),
            gpu_passes,
            extra: BTreeMap::new(),
        };
        print_entry(&entry);
        out.push(entry);
    }
    session.close_clean();
    out
}

pub fn bench_3d_modes_and_hover(
    gpu: &GpuContext,
    pkg: &Path,
    zoom_factor: f64,
    filter: Option<&str>,
) -> Vec<BenchEntry> {
    let budgets = MemoryBudgets::auto_detect();
    let run_pick = entry_matches(filter, "picking", "hover_pick_3d_ram_cached");
    let mut session = ViewerSession::open(pkg, budgets).unwrap();
    let ch_count = session.state().channels.len();
    let modes: Vec<_> = build_mode_specs(ch_count)
        .into_iter()
        .filter(|spec| entry_matches(filter, "vol_3d", spec.name))
        .collect();
    if modes.is_empty() && !run_pick {
        session.close_clean();
        return Vec::new();
    }

    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
    if (zoom_factor - 1.0).abs() > 1e-6 {
        session.dispatch(ViewerCommand::Zoom3D {
            factor: zoom_factor,
        });
    }

    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d_full = OffscreenTarget::new(gpu, 960, 720, true).unwrap();
    let t_3d_inter = OffscreenTarget::new(gpu, 720, 540, true).unwrap();
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [960, 720],
    };
    let (ready_ms, vol_lod) = wait_session_settled(
        gpu,
        &mut session,
        &mut renderer,
        [&t_xy, &t_xz, &t_yz, &t_3d_full],
        vps,
    );

    let seg_ch = session
        .annotations_mut()
        .create_seg_channel("BenchSeg")
        .unwrap();
    session.annotations_mut().select_seg_channel(seg_ch.id);
    session.annotations_mut().brush_3d = true;
    session.annotations_mut().brush_radius = 16.0;
    let dims = session.manifest().dimensions_xyz;
    let _ = session.annotations_mut().begin_seg_stroke(
        PanelKind::Xy,
        0,
        [
            f64::from(dims[0]) * 0.5,
            f64::from(dims[1]) * 0.5,
            f64::from(dims[2]) * 0.5,
        ],
        false,
        DQuat::IDENTITY,
        None,
    );
    let _ = session.annotations_mut().finish_seg_stroke(false);

    let reset_cam = |session: &mut ViewerSession| {
        session.dispatch(ViewerCommand::ResetCamera);
        if (zoom_factor - 1.0).abs() > 1e-6 {
            session.dispatch(ViewerCommand::Zoom3D {
                factor: zoom_factor,
            });
        }
    };

    let mut out = Vec::new();
    let mut timer = GpuPassTimer::new(gpu, 8);
    let mut emitted_ready = false;
    for spec in modes {
        reset_cam(&mut session);
        for &(c, vis, mode) in &spec.channels {
            session.dispatch(ViewerCommand::SetChannelVisible {
                ch: c,
                visible: vis,
            });
            session.dispatch(ViewerCommand::SetChannelMode { ch: c, mode });
        }
        let _ = session
            .annotations_mut()
            .set_seg_channel_style(seg_ch.id, spec.show_seg, 0.7);
        session.mark_all_dirty();
        let target_3d = if spec.interactive_75 {
            &t_3d_inter
        } else {
            &t_3d_full
        };
        let render_vp = target_3d.size();
        let mode_vps = PanelViewports {
            vol3d: render_vp,
            ..vps
        };
        session.update_and_render(
            gpu,
            &mut renderer,
            [&t_xy, &t_xz, &t_yz, target_3d],
            mode_vps,
            Instant::now(),
            Duration::from_millis(10),
        );
        gpu.wait_idle();

        warmup_gpu_loop(30, Duration::from_millis(350), 300, |_| {
            session.dispatch(ViewerCommand::Orbit3D {
                dx_px: 4.0,
                dy_px: 1.5,
                viewport: render_vp,
            });
            let view = session.state().camera.to_camera_view(render_vp);
            if let Some(ref mut t) = timer {
                t.reset();
            }
            renderer.render_volume_profiled(
                gpu,
                &VolumeRenderArgs {
                    manifest: session.manifest(),
                    view: &view,
                    lod: vol_lod,
                    channel_count: ch_count as u32,
                    params: &session.state().volume_params,
                    extra_lines: &[],
                    opaque_triangles: &[],
                    track_spheres: &[],
                    slice_planes_3d: &[],
                    hover: None,
                },
                target_3d,
                timer.as_mut(),
            );
            if let Some(ref mut t) = timer {
                let _ = t.resolve_and_read(gpu).unwrap();
            } else {
                gpu.wait_idle();
            }
        });

        reset_cam(&mut session);
        let mut wall_ms = Vec::with_capacity(60);
        let mut gpu_total_ms = Vec::with_capacity(60);
        let mut gpu_buckets: BTreeMap<&'static str, Vec<f64>> = BTreeMap::new();
        for _ in 0..60 {
            session.dispatch(ViewerCommand::Orbit3D {
                dx_px: 4.0,
                dy_px: 1.5,
                viewport: render_vp,
            });
            let view = session.state().camera.to_camera_view(render_vp);
            if let Some(ref mut t) = timer {
                t.reset();
            }
            let f0 = Instant::now();
            renderer.render_volume_profiled(
                gpu,
                &VolumeRenderArgs {
                    manifest: session.manifest(),
                    view: &view,
                    lod: vol_lod,
                    channel_count: ch_count as u32,
                    params: &session.state().volume_params,
                    extra_lines: &[],
                    opaque_triangles: &[],
                    track_spheres: &[],
                    slice_planes_3d: &[],
                    hover: None,
                },
                target_3d,
                timer.as_mut(),
            );
            if let Some(ref mut t) = timer {
                let mut frame_total = 0.0;
                for (lbl, ms) in t.resolve_and_read(gpu).unwrap() {
                    frame_total += ms;
                    gpu_buckets.entry(lbl).or_default().push(ms);
                }
                gpu_total_ms.push(frame_total);
            } else {
                gpu.wait_idle();
            }
            wall_ms.push(f0.elapsed().as_secs_f64() * 1000.0);
        }
        let wall = LatencyStats::from_samples(&wall_ms);
        let gpu_passes = summarize_gpu_passes(gpu_buckets);
        let primary_ms = if !gpu_total_ms.is_empty() {
            LatencyStats::from_samples(&gpu_total_ms).p50_ms
        } else {
            wall.p50_ms
        };
        let mut extra = BTreeMap::new();
        extra.insert("lod".to_string(), f64::from(vol_lod));
        extra.insert(
            "atlas_mib".to_string(),
            renderer.atlas().allocated_bytes() as f64 / (1024.0 * 1024.0),
        );
        if !emitted_ready {
            extra.insert("ready_ms".to_string(), ready_ms);
            emitted_ready = true;
        }
        let entry = BenchEntry {
            name: spec.name.to_string(),
            category: "vol_3d".to_string(),
            unit: "ms".to_string(),
            lower_is_better: true,
            value: primary_ms,
            wall: Some(wall),
            gpu_passes,
            extra,
        };
        print_entry(&entry);
        out.push(entry);
    }

    if run_pick {
        reset_cam(&mut session);
        for c in 0..ch_count {
            session.dispatch(ViewerCommand::SetChannelVisible {
                ch: c,
                visible: true,
            });
            session.dispatch(ViewerCommand::SetChannelMode {
                ch: c,
                mode: RenderMode::Mip,
            });
        }
        for i in 0..15 {
            let px = 450.0 + f64::from(i % 15) * 4.0;
            let py = 340.0 + f64::from(i % 10) * 4.0;
            let _ = session.pick_panel(PanelKind::Volume3D, px, py, vps.vol3d);
        }
        let mut pick_ms = Vec::with_capacity(60);
        let mut hits = 0usize;
        for i in 0..60 {
            let px = 450.0 + f64::from(i % 15) * 4.0;
            let py = 340.0 + f64::from(i % 10) * 4.0;
            let f0 = Instant::now();
            let res = session.pick_panel(PanelKind::Volume3D, px, py, vps.vol3d);
            pick_ms.push(f0.elapsed().as_secs_f64() * 1000.0);
            if res.hit {
                hits += 1;
            }
        }
        assert!(
            hits > 0,
            "hover_pick_3d_ram_cached must hit dataset volume at center viewport"
        );
        let pick_stats = LatencyStats::from_samples(&pick_ms);
        let mut extra = BTreeMap::new();
        extra.insert("hits".to_string(), hits as f64);
        let pick_entry = BenchEntry {
            name: "hover_pick_3d_ram_cached".to_string(),
            category: "picking".to_string(),
            unit: "ms".to_string(),
            lower_is_better: true,
            value: pick_stats.p50_ms,
            wall: Some(pick_stats),
            gpu_passes: Vec::new(),
            extra,
        };
        print_entry(&pick_entry);
        out.push(pick_entry);
    }

    session.close_clean();
    out
}

fn build_mode_specs(ch_count: usize) -> Vec<ModeBenchSpec> {
    if ch_count >= 2 {
        vec![
            ModeBenchSpec {
                name: "vol_3d_all_mip_1ch",
                channels: vec![(0, true, RenderMode::Mip), (1, false, RenderMode::Mip)],
                show_seg: false,
                interactive_75: false,
            },
            ModeBenchSpec {
                name: "vol_3d_all_mip_2ch",
                channels: vec![(0, true, RenderMode::Mip), (1, true, RenderMode::Mip)],
                show_seg: false,
                interactive_75: false,
            },
            ModeBenchSpec {
                name: "vol_3d_all_iso_2ch",
                channels: vec![(0, true, RenderMode::Iso), (1, true, RenderMode::Iso)],
                show_seg: false,
                interactive_75: false,
            },
            ModeBenchSpec {
                name: "vol_3d_all_dvr_2ch",
                channels: vec![(0, true, RenderMode::Dvr), (1, true, RenderMode::Dvr)],
                show_seg: false,
                interactive_75: false,
            },
            ModeBenchSpec {
                name: "vol_3d_general_mixed",
                channels: vec![(0, true, RenderMode::Iso), (1, true, RenderMode::Dvr)],
                show_seg: false,
                interactive_75: false,
            },
            ModeBenchSpec {
                name: "vol_3d_with_seg_overlay",
                channels: vec![(0, true, RenderMode::Mip), (1, true, RenderMode::Mip)],
                show_seg: true,
                interactive_75: false,
            },
            ModeBenchSpec {
                name: "vol_3d_interactive_75pct",
                channels: vec![(0, true, RenderMode::Mip), (1, true, RenderMode::Mip)],
                show_seg: false,
                interactive_75: true,
            },
        ]
    } else {
        vec![
            ModeBenchSpec {
                name: "vol_3d_all_mip_1ch",
                channels: vec![(0, true, RenderMode::Mip)],
                show_seg: false,
                interactive_75: false,
            },
            ModeBenchSpec {
                name: "vol_3d_all_iso_1ch",
                channels: vec![(0, true, RenderMode::Iso)],
                show_seg: false,
                interactive_75: false,
            },
            ModeBenchSpec {
                name: "vol_3d_all_dvr_1ch",
                channels: vec![(0, true, RenderMode::Dvr)],
                show_seg: false,
                interactive_75: false,
            },
        ]
    }
}

pub fn bench_playback_4d(gpu: &GpuContext, pkg: &Path, filter: Option<&str>) -> Vec<BenchEntry> {
    if !entry_matches(filter, "playback", "playback_4d_warm_fps") {
        return Vec::new();
    }
    let budgets = MemoryBudgets::auto_detect();
    let mut session = ViewerSession::open(pkg, budgets).unwrap();
    if session.manifest().timepoint_count <= 1 {
        session.close_clean();
        return Vec::new();
    }
    let mut renderer =
        VolumeRenderer::new(gpu, session.manifest().intensity_type, budgets.vram_bytes).unwrap();
    session.dispatch(ViewerCommand::SetLayout(LayoutMode::Volume3D));
    let t_xy = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_xz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_yz = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let t_3d = OffscreenTarget::new(gpu, 960, 720, true).unwrap();
    let targets = [&t_xy, &t_xz, &t_yz, &t_3d];
    let vps = PanelViewports {
        xy: [64, 64],
        xz: [64, 64],
        yz: [64, 64],
        vol3d: [960, 720],
    };
    wait_session_settled(gpu, &mut session, &mut renderer, targets, vps);

    let cold_frames = session.manifest().timepoint_count.min(48);
    let warm_frames = (session.manifest().timepoint_count * 6).clamp(48, 96);
    let mut fake_now = Instant::now();
    session.playback_mut().set_fps(120.0, 0, fake_now);
    session.playback_mut().play(0, fake_now);

    let prep_t0 = Instant::now();
    for _ in 0..500 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            fake_now,
            Duration::from_millis(20),
        );
        if rep.playback_phase == PlaybackPhase::Advancing {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    gpu.wait_idle();
    let prep_ms = prep_t0.elapsed().as_secs_f64() * 1000.0;

    let run_loop = |session: &mut ViewerSession,
                    renderer: &mut VolumeRenderer,
                    fake_now: &mut Instant,
                    target_frames: u32|
     -> f64 {
        let p0 = Instant::now();
        let mut advanced = 0u32;
        let mut last_t = session.state().timepoint;
        for _ in 0..4000 {
            *fake_now += Duration::from_millis(10);
            let rep = session.update_and_render(
                gpu,
                renderer,
                targets,
                vps,
                *fake_now,
                Duration::from_millis(20),
            );
            if rep.displayed_timepoint != last_t {
                gpu.wait_idle();
                last_t = rep.displayed_timepoint;
                advanced += 1;
                if advanced >= target_frames {
                    break;
                }
            } else if rep.playback_phase != PlaybackPhase::Advancing {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(
            advanced, target_frames,
            "playback_4d did not advance all {target_frames} requested frames (got {advanced})"
        );
        f64::from(advanced) / p0.elapsed().as_secs_f64().max(1e-6)
    };

    let cold_fps = run_loop(&mut session, &mut renderer, &mut fake_now, cold_frames);
    session.dispatch(ViewerCommand::SetTimepoint(0));
    for _ in 0..200 {
        let rep = session.update_and_render(
            gpu,
            &mut renderer,
            targets,
            vps,
            fake_now,
            Duration::from_millis(20),
        );
        if rep.playback_phase == PlaybackPhase::Advancing {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    gpu.wait_idle();
    let warm_fps = run_loop(&mut session, &mut renderer, &mut fake_now, warm_frames);
    session.playback_mut().pause();
    session.close_clean();

    let mut extra = BTreeMap::new();
    extra.insert("prep_ms".to_string(), prep_ms);
    extra.insert("cold_fps".to_string(), cold_fps);
    extra.insert("cold_frames".to_string(), f64::from(cold_frames));
    extra.insert("warm_frames".to_string(), f64::from(warm_frames));
    let entry = BenchEntry {
        name: "playback_4d_warm_fps".to_string(),
        category: "playback".to_string(),
        unit: "FPS".to_string(),
        lower_is_better: false,
        value: warm_fps,
        wall: None,
        gpu_passes: Vec::new(),
        extra,
    };
    print_entry(&entry);
    vec![entry]
}
