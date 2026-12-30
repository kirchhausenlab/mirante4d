use crate::{shared_gpu, upload_l0_bricks};
use glam::{DQuat, DVec3};
use m4d_format::{
    BRICK_CORE_DIM, BRICK_HALO, BRICK_PAYLOAD_VOXELS, BrickKey, ChannelInfo, FORMAT_VERSION,
    IntensityType, LevelInfo, Manifest, PackageReader, PackageWriter, PhysicalUnit,
};
use m4d_render::{
    CameraView, ChannelAppearance, Colormap, Filtering, FoveationParams, JitterMode,
    LightingParams, OffscreenTarget, Projection, RenderMode, SlicePlane, SlicePlane3d,
    SliceRenderArgs, TrackSphereInstance, VolumeRenderArgs, VolumeRenderParams, VolumeRenderer,
};
use m4d_testkit::goldens::{GoldenTolerance, check_golden_png};
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use uuid::Uuid;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("goldens")
}

fn diff_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join("target")
        })
        .join("golden-diffs")
}

fn build_golden_scene_pkg(dir: &Path) -> PathBuf {
    let dest = dir.join("golden_scene.m4d");
    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        package_identifier: Uuid::parse_str("22222222-3333-4444-8555-666666666666").unwrap(),
        dataset_name: "GoldenScene".to_string(),
        dataset_description: "Deterministic 3-channel golden volume".to_string(),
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
        channels: ["Sphere", "Shell", "Cloud"]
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
    let c0 = DVec3::new(26.0, 30.0, 32.0);
    let c1 = DVec3::new(40.0, 36.0, 32.0);
    let c2 = DVec3::new(32.0, 22.0, 32.0);
    for lz in 0..66usize {
        for ly in 0..66usize {
            for lx in 0..66usize {
                let idx = (lz * 66 + ly) * 66 + lx;
                let p = DVec3::new(lx as f64 - 0.5, ly as f64 - 0.5, lz as f64 - 0.5);
                let d0 = (p - c0).length();
                if d0 <= 16.0 {
                    ch0[idx] = ((1.0 - d0 / 20.0).clamp(0.0, 1.0) * 60000.0) as u16;
                }
                let d1 = (p - c1).length();
                if (9.0..=15.0).contains(&d1) {
                    ch1[idx] = 48000;
                }
                let d2 = (p - c2).length();
                if d2 <= 14.0 {
                    ch2[idx] = ((1.0 - d2 / 14.0).clamp(0.0, 1.0) * 52000.0) as u16;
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

#[test]
fn deterministic_render_goldens_cover_slice_modes_annotations_clip_foveation_and_passthrough() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg = build_golden_scene_pkg(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 128 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let mut labels = vec![0u16; 64 * 64 * 64];
    for z in 24..40 {
        for y in 42..56 {
            for x in 12..26 {
                labels[(z * 64 + y) * 64 + x] = 3;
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
        .update_palette(gpu, &[(3, [0.95, 0.2, 0.7], true)]);
    renderer.label_atlas_mut().rebuild_page_table(gpu, 0, 0);

    let gdir = golden_dir();
    let ddir = diff_dir();
    let mut failures = Vec::new();
    let slice_tol = GoldenTolerance {
        max_channel_diff: 2,
        max_outlier_pixels: 0,
        max_rmse: 1.0,
    };
    let vol_tol = GoldenTolerance {
        max_channel_diff: 8,
        max_outlier_pixels: 0,
        max_rmse: 1.0,
    };
    let foveated_tol = GoldenTolerance {
        max_channel_diff: 8,
        max_outlier_pixels: 8,
        max_rmse: 1.0,
    };
    let passthrough_tol = GoldenTolerance {
        max_channel_diff: 8,
        max_outlier_pixels: 8,
        max_rmse: 2.0,
    };
    let (w, h) = (128u32, 128u32);
    let slice_t = OffscreenTarget::new(gpu, w, h, false).unwrap();
    let vol_t = OffscreenTarget::new_with_options(gpu, w, h, true, false).unwrap();

    let mk = |mode: RenderMode, cmap: Colormap, color: [f32; 3]| ChannelAppearance {
        visible: true,
        mode,
        colormap: cmap,
        color,
        window_low: 0.0,
        window_high: 65535.0,
        gamma: 1.0,
        opacity: 1.0,
        dvr_density: 0.06,
        iso_low: 26000.0,
        iso_high: 65535.0,
        invert: false,
    };

    renderer.label_atlas_mut().set_display(true, 0, 0.65);
    renderer.update_channels(
        gpu,
        &[
            mk(RenderMode::Mip, Colormap::Viridis, [1.0, 1.0, 1.0]),
            mk(RenderMode::Mip, Colormap::Tint, [0.1, 0.9, 1.0]),
            ChannelAppearance {
                visible: false,
                ..mk(RenderMode::Mip, Colormap::Tint, [1.0, 0.5, 0.0])
            },
        ],
        IntensityType::U16,
    );
    let plane = SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 32.0), 32.0, [w, h]);
    renderer.render_slice(
        gpu,
        &SliceRenderArgs {
            manifest,
            plane: &plane,
            lod: 0,
            channel_count: 3,
            filtering: Filtering::Trilinear,
            bg_srgb: [0.05, 0.05, 0.08],
        },
        &slice_t,
    );
    if let Err(msg) = check_golden_png(
        &gdir.join("slice_2d_multichannel_labels.png"),
        &ddir,
        w,
        h,
        &slice_t.read_rgba8(gpu).unwrap(),
        slice_tol,
    ) {
        failures.push(msg);
    }

    let cam = CameraView {
        eye_world: DVec3::new(32.0, 32.0, 128.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45f64.to_radians(),
        },
        viewport: [w, h],
        near: 0.5,
        far: 500.0,
    };
    let base_vol = VolumeRenderParams {
        background_srgb: [0.02, 0.03, 0.05],
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        jitter_mode: JitterMode::Off,
        lighting: LightingParams {
            direction_view: [0.4, 0.6, 0.7],
            ambient: 0.25,
            diffuse: 0.7,
            specular: 0.2,
            tied_to_camera: false,
            world_direction_override: None,
        },
        ..Default::default()
    };

    renderer.label_atlas_mut().set_display(false, 0, 0.0);
    renderer.update_channels(
        gpu,
        &[
            mk(RenderMode::Mip, Colormap::Tint, [1.0, 0.25, 0.15]),
            mk(RenderMode::Mip, Colormap::Tint, [0.1, 0.85, 1.0]),
        ],
        IntensityType::U16,
    );
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &cam,
            lod: 0,
            channel_count: 2,
            params: &base_vol,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );
    if let Err(msg) = check_golden_png(
        &gdir.join("vol_3d_all_mip.png"),
        &ddir,
        w,
        h,
        &vol_t.read_rgba8(gpu).unwrap(),
        vol_tol,
    ) {
        failures.push(msg);
    }

    renderer.update_channels(
        gpu,
        &[mk(RenderMode::Iso, Colormap::Tint, [0.95, 0.75, 0.35])],
        IntensityType::U16,
    );
    let cut_n = DVec3::new(0.45, 0.0, -0.893).normalize();
    let clip_params = VolumeRenderParams {
        clip_plane: Some([
            cut_n.x,
            cut_n.y,
            cut_n.z,
            -cut_n.dot(DVec3::new(26.0, 30.0, 32.0)),
        ]),
        ..base_vol
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &cam,
            lod: 0,
            channel_count: 1,
            params: &clip_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );
    if let Err(msg) = check_golden_png(
        &gdir.join("vol_3d_all_iso_clip_plane.png"),
        &ddir,
        w,
        h,
        &vol_t.read_rgba8(gpu).unwrap(),
        vol_tol,
    ) {
        failures.push(msg);
    }

    renderer.update_channels(
        gpu,
        &[
            mk(RenderMode::Dvr, Colormap::Tint, [1.0, 0.3, 0.2]),
            mk(RenderMode::Dvr, Colormap::Tint, [0.2, 0.9, 0.5]),
            mk(RenderMode::Dvr, Colormap::Tint, [0.2, 0.5, 1.0]),
        ],
        IntensityType::U16,
    );
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &cam,
            lod: 0,
            channel_count: 3,
            params: &base_vol,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );
    if let Err(msg) = check_golden_png(
        &gdir.join("vol_3d_all_dvr.png"),
        &ddir,
        w,
        h,
        &vol_t.read_rgba8(gpu).unwrap(),
        vol_tol,
    ) {
        failures.push(msg);
    }

    renderer.label_atlas_mut().set_display(true, 0, 0.8);
    renderer.update_channels(
        gpu,
        &[
            mk(RenderMode::Iso, Colormap::Tint, [1.0, 0.35, 0.2]),
            mk(RenderMode::Mip, Colormap::Tint, [0.1, 0.9, 1.0]),
            mk(RenderMode::Dvr, Colormap::Tint, [0.9, 0.8, 0.1]),
        ],
        IntensityType::U16,
    );
    let track = TrackSphereInstance {
        center_world: DVec3::new(42.0, 18.0, 42.0),
        radius_world: 5.5,
        color_srgb: [0.2, 1.0, 0.3],
        pick_id: 1,
    };
    let s3d = SlicePlane3d {
        plane: SlicePlane::orthogonal_xy(DVec3::new(32.0, 32.0, 18.0), 22.0, [w, h]),
        texture_view: slice_t.color_view(),
        texture_id: slice_t.unique_id(),
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &cam,
            lod: 0,
            channel_count: 3,
            params: &base_vol,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[track],
            slice_planes_3d: &[s3d],
            hover: None,
        },
        &vol_t,
    );
    if let Err(msg) = check_golden_png(
        &gdir.join("vol_3d_general_mixed_annotations.png"),
        &ddir,
        w,
        h,
        &vol_t.read_rgba8(gpu).unwrap(),
        vol_tol,
    ) {
        failures.push(msg);
    }

    renderer.label_atlas_mut().set_display(false, 0, 0.0);
    let fov_cam = CameraView {
        eye_world: DVec3::new(22.0, 32.0, 128.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Frustum {
            tan_left: -0.75 * 1.18,
            tan_right: 0.65 * 1.18,
            tan_bottom: -0.7 * 1.18,
            tan_top: 0.7 * 1.18,
        },
        viewport: [w, h],
        near: 0.5,
        far: 500.0,
    };
    let fov_params = VolumeRenderParams {
        foveation: FoveationParams {
            strength: 3.0,
            center_ndc: [0.1, -0.05],
        },
        ..base_vol
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &fov_cam,
            lod: 0,
            channel_count: 3,
            params: &fov_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[track],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );
    if let Err(msg) = check_golden_png(
        &gdir.join("vr_stereo_foveated_left.png"),
        &ddir,
        w,
        h,
        &vol_t.read_rgba8(gpu).unwrap(),
        foveated_tol,
    ) {
        failures.push(msg);
    }

    let pt_params = VolumeRenderParams {
        passthrough_alpha: true,
        ..base_vol
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &cam,
            lod: 0,
            channel_count: 3,
            params: &pt_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &vol_t,
    );
    if let Err(msg) = check_golden_png(
        &gdir.join("vr_passthrough_alpha.png"),
        &ddir,
        w,
        h,
        &vol_t.read_rgba8(gpu).unwrap(),
        passthrough_tol,
    ) {
        failures.push(msg);
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
