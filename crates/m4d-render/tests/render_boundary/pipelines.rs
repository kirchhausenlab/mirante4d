use crate::{shared_gpu, upload_l0_bricks};
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageReader, PackageWriter, PhysicalUnit,
};
use m4d_render::{
    CameraView, ChannelAppearance, Colormap, Filtering, GpuPassTimer, JitterMode, LightingParams,
    LineVertex, OffscreenTarget, Projection, RenderMode, SlicePlane, SliceRenderArgs,
    VolumeRenderArgs, VolumeRenderParams, VolumeRenderer, linear_to_srgb, pick_slice_voxel,
    srgb_to_linear,
};
use tempfile::tempdir;
use uuid::Uuid;

fn build_3ch_slab_pkg(dir: &std::path::Path) -> std::path::PathBuf {
    let dest = dir.join("slab_3ch.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "Slab3Ch".to_string(),
        dataset_description: "3-channel analytical volume".to_string(),
        dimensions_xyz: [64, 64, 64],
        timepoint_count: 1,
        voxel_spacing_micrometers: Some([1.0, 1.0, 1.0]),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: IntensityType::U16,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels: vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
        channels: ["Ch0", "Ch1", "Ch2"]
            .into_iter()
            .map(|label| ChannelInfo {
                label: label.to_string(),
                source_type: "u16".to_string(),
                package_range: [0, 65535],
                source_range: [0.0, 65535.0],
                valid_observed_range: [0.0, 65535.0],
            })
            .collect(),
        packaged_segmentations: vec![],
        shard_count: 0,
    };

    let mut ch0 = vec![0u16; BRICK_PAYLOAD_VOXELS];
    let mut ch1 = vec![0u16; BRICK_PAYLOAD_VOXELS];
    let mut ch2 = vec![0u16; BRICK_PAYLOAD_VOXELS];
    for lz in 0..66usize {
        for ly in 0..66usize {
            for lx in 0..66usize {
                let idx = (lz * 66 + ly) * 66 + lx;
                if (26..=44).contains(&lz) {
                    ch0[idx] = 40000;
                }
                if (10..=54).contains(&lx) && (10..=54).contains(&ly) && (8..=40).contains(&lz) {
                    ch1[idx] = 32768;
                }
                if (12..=52).contains(&lx) && (12..=52).contains(&ly) && (10..=29).contains(&lz) {
                    ch2[idx] = 65535;
                }
            }
        }
    }
    let mut writer = PackageWriter::create(&dest, manifest).unwrap();
    for (c, data) in [(0u32, &ch0), (1u32, &ch1), (2u32, &ch2)] {
        writer
            .write_brick_u16(
                BrickKey {
                    t: 0,
                    c,
                    lod: 0,
                    bx: 0,
                    by: 0,
                    bz: 0,
                },
                data,
            )
            .unwrap();
    }
    let h = vec![1u64; IntensityType::U16.histogram_bins()];
    writer.finish(&[h.clone(), h.clone(), h], true).unwrap()
}

pub(crate) fn base_app(color: [f32; 3], mode: RenderMode) -> ChannelAppearance {
    ChannelAppearance {
        visible: true,
        mode,
        colormap: Colormap::Tint,
        color,
        window_low: 0.0,
        window_high: 65535.0,
        gamma: 1.0,
        opacity: 1.0,
        dvr_density: 0.05,
        iso_low: 30000.0,
        iso_high: 30000.0,
        invert: false,
    }
}

#[test]
fn all_seven_specialized_volume_pipelines_slice_occlusion_and_gpu_timestamps_match_oracles() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg = build_3ch_slab_pkg(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 128 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let apps_2ch_mip = vec![
        base_app([1.0, 0.0, 0.0], RenderMode::Mip),
        base_app([0.0, 1.0, 0.0], RenderMode::Mip),
    ];
    renderer.update_channels(gpu, &apps_2ch_mip, IntensityType::U16);

    let mut timer = GpuPassTimer::new(gpu, 16);
    let slice_target = OffscreenTarget::new(gpu, 64, 64, false).unwrap();
    let plane = SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 32.5), 32.0, [64, 64]);
    renderer.render_slice_profiled(
        gpu,
        &SliceRenderArgs {
            manifest,
            plane: &plane,
            lod: 0,
            channel_count: 2,
            filtering: Filtering::Nearest,
            bg_srgb: [0.1, 0.1, 0.1],
        },
        &slice_target,
        timer.as_mut(),
    );
    let slice_px = slice_target.read_rgba8(gpu).unwrap();
    let c = (32 * 64 + 32) * 4;
    let exp_r = (linear_to_srgb(40000.0 / 65535.0) * 255.0).round() as u8;
    let exp_g = (linear_to_srgb(32768.0 / 65535.0) * 255.0).round() as u8;
    assert!(slice_px[c].abs_diff(exp_r) <= 2);
    assert!(slice_px[c + 1].abs_diff(exp_g) <= 2);
    assert!(slice_px[c + 2] <= 2);

    let pick = pick_slice_voxel(&reader, &plane, 32.0, 32.0, 0, &apps_2ch_mip);
    assert!(pick.hit && pick.winning_channel == 0 && (pick.raw_value - 40000.0).abs() < 1e-3);

    let vol_target = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let view = CameraView {
        eye_world: DVec3::new(32.0, 32.0, -64.0),
        orientation: DQuat::from_rotation_y(std::f64::consts::PI),
        projection: Projection::Orthographic { half_height: 32.0 },
        viewport: [64, 64],
        near: 1.0,
        far: 500.0,
    };
    let vol_params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        jitter_mode: JitterMode::Off,
        ..Default::default()
    };
    let matte_params = VolumeRenderParams {
        lighting: LightingParams {
            specular: 0.0,
            ..Default::default()
        },
        ..vol_params
    };

    renderer.render_volume_profiled(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
        timer.as_mut(),
    );
    if let Some(ref mut t) = timer {
        let timings = t.resolve_and_read(gpu).unwrap();
        assert_eq!(timings.len(), 3);
        assert_eq!(timings[0].0, "slice_2d");
        assert_eq!(timings[1].0, "pass1_geom");
        assert_eq!(timings[2].0, "pass2_volume");
        for &(label, ms) in &timings {
            assert!(
                (0.0..5000.0).contains(&ms),
                "invalid GPU timestamp for {label}: {ms}ms"
            );
        }
        assert!(
            timings[2].1 > 0.0,
            "pass2_volume GPU timestamp must be strictly positive, got {}ms",
            timings[2].1
        );
    }
    let mip2_px = vol_target.read_rgba8(gpu).unwrap();
    assert!(mip2_px[c].abs_diff(exp_r) <= 3);
    assert!(mip2_px[c + 1].abs_diff(exp_g) <= 3);

    renderer.update_channels(
        gpu,
        &[base_app([1.0, 0.0, 0.0], RenderMode::Mip)],
        IntensityType::U16,
    );
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
    );
    let mip1_px = vol_target.read_rgba8(gpu).unwrap();
    assert!(mip1_px[c].abs_diff(exp_r) <= 3 && mip1_px[c + 1] <= 2 && mip1_px[c + 2] <= 2);

    let dvr_app = base_app([0.0, 0.0, 1.0], RenderMode::Dvr);
    let mut dvr_single_visible = vec![
        ChannelAppearance {
            visible: false,
            ..dvr_app
        },
        ChannelAppearance {
            visible: false,
            ..dvr_app
        },
        dvr_app,
    ];
    dvr_single_visible[2].dvr_density = 0.05;
    renderer.update_channels(gpu, &dvr_single_visible, IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 3,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
    );
    let dvr1_px = vol_target.read_rgba8(gpu).unwrap();
    let expected_alpha = 1.0 - (-0.05_f32 * 20.0).exp();
    let expected_b = (linear_to_srgb(expected_alpha) * 255.0).round() as u8;
    assert!(
        dvr1_px[c + 2].abs_diff(expected_b) <= 12 && dvr1_px[c] < 4,
        "AllDvr×One Beer-Lambert blue got {}, expected ~{expected_b} (rgba={:?})",
        dvr1_px[c + 2],
        &dvr1_px[c..c + 4]
    );

    let dvr_multi = vec![
        base_app([1.0, 0.0, 0.0], RenderMode::Dvr),
        base_app([0.0, 1.0, 0.0], RenderMode::Dvr),
        base_app([0.0, 0.0, 1.0], RenderMode::Dvr),
    ];
    renderer.update_channels(gpu, &dvr_multi, IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 3,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
    );
    let dvr_multi_px = vol_target.read_rgba8(gpu).unwrap();
    assert!(
        dvr_multi_px[c] > 40 && dvr_multi_px[c + 1] > 100 && dvr_multi_px[c + 2] > 120,
        "AllDvr×Multi must accumulate all 3 DVR channels: {:?}",
        &dvr_multi_px[c..c + 4]
    );

    let mut iso_multi = vec![
        base_app([1.0, 0.0, 0.0], RenderMode::Iso),
        base_app([0.0, 1.0, 0.0], RenderMode::Iso),
    ];
    iso_multi[0].iso_low = 30000.0;
    iso_multi[0].iso_high = 30000.0;
    iso_multi[1].iso_low = 25000.0;
    iso_multi[1].iso_high = 25000.0;
    renderer.update_channels(gpu, &iso_multi, IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &matte_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
    );
    let iso_front_green = vol_target.read_rgba8(gpu).unwrap();
    assert!(
        iso_front_green[c + 1] > 170 && iso_front_green[c] < 15 && iso_front_green[c + 2] < 15,
        "AllIso×Multi must shade front-most ch1 green isosurface: {:?}",
        &iso_front_green[c..c + 4]
    );

    iso_multi[1].iso_low = 50000.0;
    iso_multi[1].iso_high = 50000.0;
    renderer.update_channels(gpu, &iso_multi, IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &matte_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
    );
    let iso_back_red = vol_target.read_rgba8(gpu).unwrap();
    assert!(
        iso_back_red[c] > 170 && iso_back_red[c + 1] < 15 && iso_back_red[c + 2] < 15,
        "AllIso×Multi must fall through unmet ch1 threshold to ch0 red isosurface: {:?}",
        &iso_back_red[c..c + 4]
    );

    let mut general_apps = vec![
        base_app([1.0, 0.0, 0.0], RenderMode::Iso),
        base_app([0.0, 1.0, 0.0], RenderMode::Mip),
        base_app([0.0, 0.0, 1.0], RenderMode::Dvr),
    ];
    general_apps[0].iso_low = 35000.0;
    general_apps[0].iso_high = 35000.0;
    general_apps[2].dvr_density = 0.04;
    renderer.update_channels(gpu, &general_apps, IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 3,
            params: &matte_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
    );
    let gen_px = vol_target.read_rgba8(gpu).unwrap();
    let dvr_front_alpha = 1.0 - (-0.04_f32 * 16.0).exp();
    let exp_gen_b = (linear_to_srgb(dvr_front_alpha) * 255.0).round() as u8;
    let exp_gen_g = (linear_to_srgb(32768.0 / 65535.0) * 255.0).round() as u8;
    assert!(
        gen_px[c] > 110
            && gen_px[c + 1].abs_diff(exp_gen_g) <= 25
            && gen_px[c + 2].abs_diff(exp_gen_b) <= 25,
        "General matte ISO(back)+MIP(front)+DVR(front) must compose R, G(~{exp_gen_g}), B(~{exp_gen_b}): {:?}",
        &gen_px[c..c + 4]
    );

    let iso_single = vec![base_app([1.0, 0.0, 0.0], RenderMode::Iso)];
    renderer.update_channels(gpu, &iso_single, IntensityType::U16);
    let behind_z = (55.0 - view.eye_world.z) as f32;
    let front_z = (5.0 - view.eye_world.z) as f32;
    let make_tri = |z: f32, col: [f32; 3]| {
        [
            LineVertex {
                pos: [-20.0, -20.0, z],
                color: col,
            },
            LineVertex {
                pos: [20.0, -20.0, z],
                color: col,
            },
            LineVertex {
                pos: [0.0, 20.0, z],
                color: col,
            },
        ]
    };
    let behind_tri = make_tri(behind_z, [0.0, srgb_to_linear(1.0), 0.0]);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &behind_tri,
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
    );
    let occ_px = vol_target.read_rgba8(gpu).unwrap();
    assert!(occ_px[c] > 180 && occ_px[c + 1].abs_diff(occ_px[c + 2]) <= 1);

    let front_tri = make_tri(front_z, [0.0, 0.0, srgb_to_linear(1.0)]);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &vol_params,
            extra_lines: &[],
            opaque_triangles: &front_tri,
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_target,
    );
    let front_px = vol_target.read_rgba8(gpu).unwrap();
    assert!(front_px[c + 2] > 240 && front_px[c] < 20);
}
