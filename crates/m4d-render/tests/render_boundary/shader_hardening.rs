use crate::{shared_gpu, upload_l0_bricks};
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BrickKey, ChannelInfo, FORMAT_VERSION, IntensityType, LevelInfo,
    Manifest, PackageReader, PhysicalUnit,
};
use m4d_render::{
    CameraView, ChannelAppearance, ChannelGpu, ClipBounds, Colormap, ENTRY_CONSTANT, Filtering,
    JitterMode, LightingParams, OffscreenTarget, PageTableEntry, Projection, RenderMode,
    TrackSphereInstance, VolumePickQuery, VolumeRenderArgs, VolumeRenderParams, VolumeRenderer,
    linear_to_srgb, pick_volume_ray_cached, srgb_to_linear,
};
use m4d_testkit::packages::build_sphere_pkg;
use tempfile::tempdir;
use uuid::Uuid;

pub(crate) fn simple_manifest(
    dims: [u32; 3],
    spacing: [f64; 3],
    intensity: IntensityType,
    channel_count: usize,
    levels: Vec<LevelInfo>,
) -> Manifest {
    let max_u16 = intensity.max_value();
    let src_type = match intensity {
        IntensityType::U8 => "u8",
        IntensityType::U16 => "u16",
    };
    Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::new_v4(),
        dataset_name: "HardeningTest".to_string(),
        dataset_description: String::new(),
        dimensions_xyz: dims,
        timepoint_count: 1,
        voxel_spacing_micrometers: Some(spacing),
        preferred_physical_unit: Some(PhysicalUnit::Micrometer),
        time_step_seconds: None,
        glass_reference: None,
        intensity_type: intensity,
        brick_core_dim: BRICK_CORE_DIM,
        brick_halo: BRICK_HALO,
        levels,
        channels: (0..channel_count)
            .map(|i| ChannelInfo {
                label: format!("Ch{i}"),
                source_type: src_type.to_string(),
                package_range: [0, max_u16],
                source_range: [0.0, f64::from(max_u16)],
                valid_observed_range: [0.0, f64::from(max_u16)],
            })
            .collect(),
        packaged_segmentations: vec![],
        shard_count: 0,
    }
}

pub(crate) fn default_view(eye: DVec3, viewport: [u32; 2]) -> CameraView {
    CameraView {
        eye_world: eye,
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45.0_f64.to_radians(),
        },
        viewport,
        near: 0.5,
        far: 500.0,
    }
}

#[test]
fn iso_lighting_nan_guards_and_cpu_float_sanitization() {
    assert_eq!(srgb_to_linear(f32::NAN), 0.0);
    assert_eq!(srgb_to_linear(f32::INFINITY), 0.0);
    assert_eq!(linear_to_srgb(f32::NAN), 0.0);
    assert_eq!(linear_to_srgb(f32::NEG_INFINITY), 0.0);

    let nan_app = ChannelAppearance {
        visible: true,
        mode: RenderMode::Iso,
        colormap: Colormap::Tint,
        color: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        window_low: f32::NAN,
        window_high: f32::NAN,
        gamma: f32::NAN,
        opacity: f32::NAN,
        dvr_density: f32::NAN,
        iso_low: f32::NAN,
        iso_high: f32::NAN,
        invert: false,
    };
    let gpu_ch = ChannelGpu::from_appearance(0, &nan_app, f32::NAN);
    assert!(gpu_ch.color_rgb.iter().all(|v| v.is_finite()));
    assert!(gpu_ch.opacity.is_finite() && gpu_ch.opacity == 0.0);
    assert!(gpu_ch.window_low.is_finite() && gpu_ch.window_high.is_finite());
    assert!(gpu_ch.inv_gamma.is_finite() && gpu_ch.inv_gamma == 1.0);
    assert!(gpu_ch.dvr_density.is_finite() && gpu_ch.dvr_density == 0.0);
    assert!(gpu_ch.iso_low.is_finite() && gpu_ch.iso_high.is_finite());
    assert!(gpu_ch.iso_high >= gpu_ch.iso_low);

    let mip_nan_pick = ChannelAppearance {
        mode: RenderMode::Mip,
        window_low: f32::NAN,
        window_high: f32::NAN,
        gamma: f32::NAN,
        opacity: 1.0,
        ..nan_app
    };
    let manifest_nan = simple_manifest(
        [64, 64, 64],
        [1.0, 1.0, 1.0],
        IntensityType::U16,
        1,
        vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
    );
    let view_nan = default_view(DVec3::new(32.0, 32.0, 120.0), [64, 64]);
    let pick_nan_win = pick_volume_ray_cached(
        &manifest_nan,
        &VolumePickQuery {
            view: &view_nan,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Nearest,
            clip: &ClipBounds::default(),
            clip_plane: Some([0.0, 0.0, 1.0, f64::NAN]),
            appearances: &[mip_nan_pick],
            pick_labels: false,
            section_planes: &[],
        },
        |_, _, _, _| Some(30000.0),
        |_| 0,
    );
    assert!(pick_nan_win.hit && (pick_nan_win.raw_value - 30000.0).abs() < 1e-3);
    let pick_nan_raw = pick_volume_ray_cached(
        &manifest_nan,
        &VolumePickQuery {
            view: &view_nan,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Nearest,
            clip: &ClipBounds::default(),
            clip_plane: None,
            appearances: &[mip_nan_pick],
            pick_labels: false,
            section_planes: &[],
        },
        |_, _, _, _| Some(f32::NAN),
        |_| 0,
    );
    assert!(!pick_nan_raw.hit);

    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let (pkg, _) = build_sphere_pkg(
        dir.path(),
        "nan_iso",
        DVec3::splat(32.0),
        18.0,
        50000,
        false,
    );
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let iso_app = ChannelAppearance {
        visible: true,
        mode: RenderMode::Iso,
        colormap: Colormap::Tint,
        color: [1.0, 0.8, 0.5],
        window_low: 0.0,
        window_high: 65535.0,
        gamma: f32::NAN,
        opacity: 1.0,
        dvr_density: 0.1,
        iso_low: 25000.0,
        iso_high: 65535.0,
        invert: false,
    };
    renderer.update_channels(gpu, &[iso_app], IntensityType::U16);
    let target = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let view = default_view(DVec3::new(32.0, 32.0, 120.0), [64, 64]);
    let center = (32 * 64 + 32) * 4;

    let degenerate_light = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        lighting: LightingParams {
            direction_view: [0.0, 0.0, -1.0],
            ambient: 0.25,
            diffuse: 0.75,
            specular: 0.5,
            tied_to_camera: false,
            world_direction_override: Some([0.0, 0.0, -1.0]),
        },
        ..Default::default()
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &degenerate_light,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px_a = target.read_rgba8(gpu).unwrap();
    let exp_r = (linear_to_srgb(0.25) * 255.0).round() as u8;
    assert!(
        px_a[center].abs_diff(exp_r) <= 4,
        "ldir == rd must shade pure ambient (~{exp_r}), got {:?}",
        &px_a[center..center + 4]
    );

    let zero_nan_light = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        lighting: LightingParams {
            direction_view: [0.0, 0.0, 0.0],
            ambient: f32::NAN,
            diffuse: f32::NAN,
            specular: f32::NAN,
            tied_to_camera: false,
            world_direction_override: Some([0.0, 0.0, 0.0]),
        },
        ..Default::default()
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &zero_nan_light,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px_b = target.read_rgba8(gpu).unwrap();
    assert!(
        px_b[center] > 140 && px_b[center + 1] > 100,
        "zero/NaN light must fallback cleanly to lit surface: {:?}",
        &px_b[center..center + 4]
    );

    let mip_nan_win = ChannelAppearance {
        mode: RenderMode::Mip,
        window_low: f32::NAN,
        window_high: f32::NAN,
        gamma: f32::NAN,
        color: [0.0, 1.0, 0.5],
        ..iso_app
    };
    renderer.update_channels(gpu, &[mip_nan_win], IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &zero_nan_light,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px_c = target.read_rgba8(gpu).unwrap();
    assert!(
        px_c[center + 1] > 180 && px_c[center] < 20,
        "MIP with NaN window/gamma must sanitize cleanly: {:?}",
        &px_c[center..center + 4]
    );
}

#[test]
fn track_sphere_front_hemisphere_behind_camera_occludes_volume() {
    let gpu = shared_gpu();
    let manifest = simple_manifest(
        [64, 64, 64],
        [1.0, 1.0, 1.0],
        IntensityType::U8,
        1,
        vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
    );
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, 32 * 1024 * 1024).unwrap();
    renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 0,
            by: 0,
            bz: 0,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: 0,
            min_max: PageTableEntry::pack_min_max(200, 200),
            flags: ENTRY_CONSTANT,
            _pad: 0,
        }],
    );
    let red_dvr = ChannelAppearance {
        mode: RenderMode::Dvr,
        color: [1.0, 0.0, 0.0],
        dvr_density: 1.0,
        ..ChannelAppearance::default_for_channel(0, 0.0, 255.0)
    };
    renderer.update_channels(gpu, &[red_dvr], IntensityType::U8);

    let target = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let view = default_view(DVec3::new(32.0, 32.0, 48.0), [64, 64]);
    let sphere = TrackSphereInstance {
        center_world: DVec3::new(32.0, 32.0, 45.0),
        radius_world: 8.0,
        color_srgb: [0.0, 0.0, 1.0],
        pick_id: 1,
    };
    let params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        ..Default::default()
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[sphere],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px = target.read_rgba8(gpu).unwrap();
    let c = (32 * 64 + 32) * 4;
    assert!(
        px[c + 2] > 180 && px[c] < 20,
        "track sphere front hemisphere behind camera must clamp depth to 0.0 and occlude volume, got {:?}",
        &px[c..c + 4]
    );
}

#[test]
fn per_sample_jitter_single_channel_iso_and_mip_label_match_surface() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let (pkg, _) = build_sphere_pkg(
        dir.path(),
        "per_sample_jitter",
        DVec3::splat(32.0),
        18.0,
        50000,
        false,
    );
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let mut labels = vec![0u16; 64 * 64 * 64];
    for z in 48..56 {
        for y in 20..44 {
            for x in 20..44 {
                labels[(z * 64 + y) * 64 + x] = 5;
            }
        }
    }
    renderer
        .label_atlas_mut()
        .upload_chunk(
            gpu,
            BrickKey {
                t: 0,
                c: 0,
                lod: 0,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &labels,
        )
        .unwrap();
    renderer
        .label_atlas_mut()
        .update_palette(gpu, &[(5, [0.1, 0.9, 1.0], true)]);
    renderer.label_atlas_mut().rebuild_page_table(gpu, 0, 0);

    let target = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    let view = default_view(DVec3::new(32.0, 32.0, 120.0), [64, 64]);
    let params_off = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        jitter_mode: JitterMode::Off,
        jitter_strength: 1.0,
        ..Default::default()
    };
    let params_ps = VolumeRenderParams {
        jitter_mode: JitterMode::PerSample,
        ..params_off
    };

    let iso_app = ChannelAppearance {
        mode: RenderMode::Iso,
        color: [1.0, 0.7, 0.2],
        iso_low: 25000.0,
        iso_high: 65535.0,
        ..ChannelAppearance::default_for_channel(0, 0.0, 65535.0)
    };
    renderer.label_atlas_mut().set_display(false, 0, 0.0);
    renderer.update_channels(gpu, &[iso_app], IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &params_off,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let iso_off = target.read_rgba8(gpu).unwrap();
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &params_ps,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let iso_ps = target.read_rgba8(gpu).unwrap();
    let mean_diff_iso: f64 = iso_off
        .iter()
        .zip(&iso_ps)
        .map(|(a, b)| f64::from(a.abs_diff(*b)))
        .sum::<f64>()
        / iso_off.len() as f64;
    let c = (32 * 64 + 32) * 4;
    assert!(
        iso_ps[c] > 140 && mean_diff_iso < 12.0,
        "PerSample ISO center={:?}, mean_diff={mean_diff_iso:.2}",
        &iso_ps[c..c + 4]
    );

    let mip_app = ChannelAppearance {
        mode: RenderMode::Mip,
        color: [1.0, 0.2, 0.1],
        ..ChannelAppearance::default_for_channel(0, 0.0, 65535.0)
    };
    renderer.label_atlas_mut().set_display(true, 0, 1.0);
    renderer.update_channels(gpu, &[mip_app], IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &params_off,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let mip_off = target.read_rgba8(gpu).unwrap();
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &params_ps,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let mip_ps = target.read_rgba8(gpu).unwrap();
    assert!(
        mip_ps[c + 2] > 120
            && mip_ps[c + 1] > 120
            && mip_ps[c].abs_diff(mip_off[c]) <= 25
            && mip_ps[c + 1].abs_diff(mip_off[c + 1]) <= 25
            && mip_ps[c + 2].abs_diff(mip_off[c + 2]) <= 25,
        "PerSample MIP+label center={:?} vs off={:?}",
        &mip_ps[c..c + 4],
        &mip_off[c..c + 4]
    );
}

#[test]
fn anisotropic_label_lod_normals_are_isotropic_in_physical_space() {
    let gpu = shared_gpu();
    let manifest = simple_manifest(
        [128, 128, 64],
        [1.0, 1.0, 2.0],
        IntensityType::U8,
        1,
        vec![
            LevelInfo {
                dimensions_xyz: [128, 128, 64],
                scale_xyz: [1, 1, 1],
            },
            LevelInfo {
                dimensions_xyz: [64, 64, 64],
                scale_xyz: [2, 2, 1],
            },
        ],
    );
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U8, 32 * 1024 * 1024).unwrap();
    renderer.update_channels(
        gpu,
        &[ChannelAppearance::default_for_channel(0, 0.0, 255.0)],
        IntensityType::U8,
    );

    let mut labels = vec![0u16; 64 * 64 * 64];
    for z in 20..44usize {
        for y in 20..44usize {
            for x in 20..44usize {
                labels[(z * 64 + y) * 64 + x] = 1;
            }
        }
    }
    renderer
        .label_atlas_mut()
        .upload_chunk(
            gpu,
            BrickKey {
                t: 0,
                c: 0,
                lod: 1,
                bx: 0,
                by: 0,
                bz: 0,
            },
            &labels,
        )
        .unwrap();
    renderer
        .label_atlas_mut()
        .update_palette(gpu, &[(1, [1.0, 1.0, 1.0], true)]);
    renderer.label_atlas_mut().rebuild_page_table(gpu, 0, 0);
    renderer.label_atlas_mut().set_display_lods(None, Some(1));
    renderer.label_atlas_mut().set_display(true, 0, 1.0);

    let target = OffscreenTarget::new(gpu, 128, 128, true).unwrap();
    let view = CameraView {
        eye_world: DVec3::new(64.0, 64.0, 240.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Orthographic { half_height: 64.0 },
        viewport: [128, 128],
        near: 1.0,
        far: 500.0,
    };
    let params_x = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        lighting: LightingParams {
            direction_view: [1.0, 0.0, 0.0],
            ambient: 0.0,
            diffuse: 1.0,
            specular: 0.0,
            tied_to_camera: false,
            world_direction_override: Some([1.0, 0.0, 0.0]),
        },
        ..Default::default()
    };
    let params_z = VolumeRenderParams {
        lighting: LightingParams {
            world_direction_override: Some([0.0, 0.0, 1.0]),
            ..params_x.lighting
        },
        ..params_x
    };

    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &params_x,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px_x = target.read_rgba8(gpu).unwrap();
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest: &manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &params_z,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px_z = target.read_rgba8(gpu).unwrap();

    let edge_i = (64 * 128 + 87) * 4;
    let exp_45 = (linear_to_srgb(std::f32::consts::FRAC_1_SQRT_2) * 255.0).round() as u8;
    assert!(
        px_x[edge_i].abs_diff(px_z[edge_i]) <= 3
            && px_x[edge_i].abs_diff(exp_45) <= 6
            && px_z[edge_i].abs_diff(exp_45) <= 6,
        "anisotropic label LOD 1 normals must be isotropic at +X/+Z edge (expected ~{exp_45}): x={}, z={}",
        px_x[edge_i],
        px_z[edge_i]
    );
}

#[test]
fn mip_ultra_narrow_and_out_of_range_windows_normal_and_inverted() {
    let gpu = shared_gpu();
    let manifest = simple_manifest(
        [64, 64, 64],
        [1.0, 1.0, 1.0],
        IntensityType::U16,
        1,
        vec![LevelInfo {
            dimensions_xyz: [64, 64, 64],
            scale_xyz: [1, 1, 1],
        }],
    );
    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 32 * 1024 * 1024).unwrap();
    renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 0,
            by: 0,
            bz: 0,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: 0,
            min_max: PageTableEntry::pack_min_max(32768, 32768),
            flags: ENTRY_CONSTANT,
            _pad: 0,
        }],
    );

    let target = OffscreenTarget::new(gpu, 32, 32, true).unwrap();
    let view = default_view(DVec3::new(32.0, 32.0, 140.0), [32, 32]);
    let params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        ..Default::default()
    };
    let render_center = |renderer: &mut VolumeRenderer, app: ChannelAppearance| -> u8 {
        renderer.update_channels(gpu, &[app], IntensityType::U16);
        renderer.render_volume(
            gpu,
            &VolumeRenderArgs {
                manifest: &manifest,
                view: &view,
                lod: 0,
                channel_count: 1,
                params: &params,
                extra_lines: &[],
                opaque_triangles: &[],
                track_spheres: &[],
                slice_planes_3d: &[],
                hover: None,
            },
            &target,
        );
        let px = target.read_rgba8(gpu).unwrap();
        px[(16 * 32 + 16) * 4]
    };

    let base = ChannelAppearance {
        visible: true,
        mode: RenderMode::Mip,
        colormap: Colormap::Tint,
        color: [1.0, 1.0, 1.0],
        window_low: 32768.0,
        window_high: 32768.0,
        gamma: 1.0,
        opacity: 1.0,
        dvr_density: 1.0,
        iso_low: 0.0,
        iso_high: 65535.0,
        invert: true,
    };
    let ultra_narrow_inv = render_center(&mut renderer, base);
    assert!(
        ultra_narrow_inv > 240,
        "ultra-narrow inverted MIP at raw == window_low must saturate bright, got {ultra_narrow_inv}"
    );

    let ultra_narrow_inv_mid = render_center(
        &mut renderer,
        ChannelAppearance {
            window_low: 32768.0 - 0.0327675,
            window_high: 32768.0 - 0.0327675,
            invert: true,
            ..base
        },
    );
    assert!(
        ultra_narrow_inv_mid > 100 && ultra_narrow_inv_mid < 240,
        "ultra-narrow inverted MIP at raw == window_low + 0.5*span must not skip brick as black, got {ultra_narrow_inv_mid}"
    );

    let low_contrast_norm = render_center(
        &mut renderer,
        ChannelAppearance {
            window_low: -65535.0,
            window_high: 131070.0,
            invert: false,
            ..base
        },
    );
    let low_contrast_inv = render_center(
        &mut renderer,
        ChannelAppearance {
            window_low: -65535.0,
            window_high: 131070.0,
            invert: true,
            ..base
        },
    );
    let exp_mid = (linear_to_srgb(0.5) * 255.0).round() as u8;
    assert!(
        low_contrast_norm.abs_diff(exp_mid) <= 4 && low_contrast_inv.abs_diff(exp_mid) <= 4,
        "out-of-range low-contrast MIP must shade mid-grey (~{exp_mid}), got norm={low_contrast_norm}, inv={low_contrast_inv}"
    );
}
