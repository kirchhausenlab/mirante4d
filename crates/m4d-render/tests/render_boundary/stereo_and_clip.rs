use crate::{shared_gpu, upload_l0_bricks};
use glam::{DQuat, DVec3};
use m4d_format::{IntensityType, PackageReader};
use m4d_render::{
    CameraView, ChannelAppearance, ClipBounds, Colormap, Filtering, FoveationParams, HoverAid,
    LightingParams, OffscreenTarget, Projection, R8AlphaPackPass, RenderMode, RgbaToNv12Pass,
    TrackSphereInstance, VolumePickQuery, VolumeRenderArgs, VolumeRenderParams, VolumeRenderer,
    pick_volume_ray_cached,
};
use m4d_testkit::packages::build_sphere_pkg;
use tempfile::tempdir;

fn centroid_x(rgba: &[u8], w: u32, h: u32) -> f64 {
    let mut sum_x = 0.0;
    let mut sum_w = 0.0;
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let lum = f64::from(rgba[i]) + f64::from(rgba[i + 1]) + f64::from(rgba[i + 2]);
            if lum > 30.0 {
                sum_x += f64::from(x) * lum;
                sum_w += lum;
            }
        }
    }
    assert!(sum_w > 0.0);
    sum_x / sum_w
}

#[test]
fn asymmetric_frustum_stereo_parallax_and_detached_world_lighting() {
    let view = CameraView {
        eye_world: DVec3::ZERO,
        orientation: DQuat::from_rotation_y(0.25),
        projection: Projection::Frustum {
            tan_left: -0.8,
            tan_right: 0.4,
            tan_bottom: -0.5,
            tan_top: 0.7,
        },
        viewport: [128, 96],
        near: 5e-6,
        far: 10.0,
    };
    for &(px, py) in &[(0.0, 0.0), (63.5, 47.5), (127.0, 95.0), (20.0, 70.0)] {
        let (origin, dir) = view.pixel_ray_camera_relative(px, py);
        let ndc_x = ((px + 0.5) / 128.0) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((py + 0.5) / 96.0) * 2.0;
        let tx = 0.5 * ((0.4 - (-0.8)) * ndc_x + (0.4 + (-0.8)));
        let ty = 0.5 * ((0.7 - (-0.5)) * ndc_y + (0.7 + (-0.5)));
        let expected_dir = (view.orientation * DVec3::new(tx, ty, -1.0).normalize()).as_vec3();
        assert!((dir - expected_dir).length() < 1e-4 && origin.length() < 1e-4);
    }

    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let (pkg, _) = build_sphere_pkg(
        dir.path(),
        "stereo_sphere",
        DVec3::splat(32.0),
        14.0,
        60000,
        true,
    );
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let app = ChannelAppearance {
        visible: true,
        mode: RenderMode::Mip,
        colormap: Colormap::Tint,
        color: [1.0, 1.0, 1.0],
        window_low: 10000.0,
        window_high: 60000.0,
        gamma: 1.0,
        opacity: 1.0,
        dvr_density: 0.1,
        iso_low: 25000.0,
        iso_high: 60000.0,
        invert: false,
    };
    renderer.update_channels(gpu, &[app], IntensityType::U16);

    let left_t = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    let right_t = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    let left_view = CameraView {
        eye_world: DVec3::new(22.0, 32.0, 132.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Frustum {
            tan_left: -0.65,
            tan_right: 0.55,
            tan_bottom: -0.6,
            tan_top: 0.6,
        },
        viewport: [64, 64],
        near: 0.1,
        far: 500.0,
    };
    let right_view = CameraView {
        eye_world: DVec3::new(42.0, 32.0, 132.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Frustum {
            tan_left: -0.55,
            tan_right: 0.65,
            tan_bottom: -0.6,
            tan_top: 0.6,
        },
        viewport: [64, 64],
        near: 0.1,
        far: 500.0,
    };
    let params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        ..Default::default()
    };
    for (v, t) in [(&left_view, &left_t), (&right_view, &right_t)] {
        renderer.render_volume(
            gpu,
            &VolumeRenderArgs {
                manifest,
                view: v,
                lod: 0,
                channel_count: 1,
                params: &params,
                extra_lines: &[],
                opaque_triangles: &[],
                track_spheres: &[],
                slice_planes_3d: &[],
                hover: None,
            },
            t,
        );
    }
    let cx_l = centroid_x(&left_t.read_rgba8(gpu).unwrap(), 64, 64);
    let cx_r = centroid_x(&right_t.read_rgba8(gpu).unwrap(), 64, 64);
    let proj_x = |v: &CameraView| -> f64 {
        let clip = v.camera_relative_view_proj()
            * (DVec3::splat(32.0) - v.eye_world).as_vec3().extend(1.0);
        (f64::from(clip.x / clip.w) + 1.0) * 32.0 - 0.5
    };
    assert!((cx_l - proj_x(&left_view)).abs() < 2.0);
    assert!((cx_r - proj_x(&right_view)).abs() < 2.0);
    assert!(cx_l > cx_r + 10.0);

    let iso_app = ChannelAppearance {
        mode: RenderMode::Iso,
        window_low: 0.0,
        window_high: 65535.0,
        iso_low: 25000.0,
        iso_high: 65535.0,
        ..app
    };
    renderer.update_channels(gpu, &[iso_app], IntensityType::U16);
    let light_params = VolumeRenderParams {
        lighting: LightingParams {
            direction_view: [1.0, 0.0, 0.0],
            ambient: 0.1,
            diffuse: 0.9,
            specular: 0.0,
            tied_to_camera: false,
            world_direction_override: None,
        },
        ..params
    };
    let front_view = CameraView {
        eye_world: DVec3::new(32.0, 32.0, 120.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45f64.to_radians(),
        },
        viewport: [64, 64],
        near: 0.5,
        far: 500.0,
    };
    let back_view = CameraView {
        eye_world: DVec3::new(32.0, 32.0, -56.0),
        orientation: DQuat::from_rotation_y(std::f64::consts::PI),
        ..front_view
    };
    let target = OffscreenTarget::new(gpu, 64, 64, true).unwrap();
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &front_view,
            lod: 0,
            channel_count: 1,
            params: &light_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let front_px = target.read_rgba8(gpu).unwrap();
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &back_view,
            lod: 0,
            channel_count: 1,
            params: &light_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let back_px = target.read_rgba8(gpu).unwrap();
    let avg_half = |px: &[u8], x0: u32, x1: u32| -> f64 {
        let mut s = 0.0;
        let mut n = 0.0;
        for y in 20..44 {
            for x in x0..x1 {
                s += f64::from(px[((y * 64 + x) * 4) as usize]);
                n += 1.0;
            }
        }
        s / n
    };
    assert!(avg_half(&front_px, 34, 46) > avg_half(&front_px, 18, 30) + 30.0);
    assert!(avg_half(&back_px, 18, 30) > avg_half(&back_px, 34, 46) + 30.0);

    let mut override_params = light_params;
    override_params.lighting.tied_to_camera = true;
    override_params.lighting.world_direction_override = Some([0.0, 1.0, 0.0]);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &front_view,
            lod: 0,
            channel_count: 1,
            params: &override_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let up_px = target.read_rgba8(gpu).unwrap();
    let avg_vert = |px: &[u8], y0: u32, y1: u32| -> f64 {
        let mut s = 0.0;
        let mut n = 0.0;
        for y in y0..y1 {
            for x in 20..44 {
                s += f64::from(px[((y * 64 + x) * 4) as usize]);
                n += 1.0;
            }
        }
        s / n
    };
    assert!(avg_vert(&up_px, 18, 30) > avg_vert(&up_px, 34, 46) + 30.0);
}

#[test]
fn foveation_hybrid_pass1_pass2_alignment_and_nv12_bt709_seam_isolation() {
    let fov = FoveationParams {
        strength: 3.0,
        center_ndc: [0.18, -0.12],
    };
    for &(x, y) in &[
        (-0.95f32, -0.85),
        (0.18, -0.12),
        (0.75, 0.65),
        (0.99, -0.99),
    ] {
        let inv = fov.inverse_warp_ndc(fov.forward_warp_ndc([x, y]));
        assert!((inv[0] - x).abs() < 1e-4 && (inv[1] - y).abs() < 1e-4);
    }

    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let sphere_center = DVec3::new(46.0, 22.0, 32.0);
    let (pkg, _) = build_sphere_pkg(dir.path(), "fov_sphere", sphere_center, 10.0, 55000, false);
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);
    renderer.update_channels(
        gpu,
        &[ChannelAppearance {
            visible: true,
            mode: RenderMode::Iso,
            colormap: Colormap::Tint,
            color: [1.0, 0.1, 0.1],
            window_low: 0.0,
            window_high: 65535.0,
            gamma: 1.0,
            opacity: 1.0,
            dvr_density: 0.1,
            iso_low: 30000.0,
            iso_high: 65535.0,
            invert: false,
        }],
        IntensityType::U16,
    );

    let (eye_w, eye_h) = (128u32, 128u32);
    let target = OffscreenTarget::new_with_options(gpu, eye_w, eye_h, true, false).unwrap();
    let view = CameraView {
        eye_world: DVec3::new(32.0, 32.0, 128.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Frustum {
            tan_left: -0.75 * 1.18,
            tan_right: 0.75 * 1.18,
            tan_bottom: -0.75 * 1.18,
            tan_top: 0.75 * 1.18,
        },
        viewport: [eye_w, eye_h],
        near: 0.5,
        far: 500.0,
    };
    let clip =
        view.camera_relative_view_proj() * (sphere_center - view.eye_world).as_vec3().extend(1.0);
    let warped_ndc = fov.forward_warp_ndc([clip.x / clip.w, clip.y / clip.w]);
    let wx = (((warped_ndc[0] + 1.0) * 0.5) * (eye_w as f32)).clamp(0.0, (eye_w - 1) as f32) as u32;
    let wy = (((1.0 - warped_ndc[1]) * 0.5) * (eye_h as f32)).clamp(0.0, (eye_h - 1) as f32) as u32;
    let params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        foveation: fov,
        ..Default::default()
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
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
    let px_vol = target.read_rgba8(gpu).unwrap();
    let idx = ((wy * eye_w + wx) * 4) as usize;
    assert!(px_vol[idx] > 200 && px_vol[idx] > px_vol[idx + 2].saturating_add(80));

    let occluder = TrackSphereInstance {
        center_world: DVec3::new(46.0, 22.0, 48.0),
        radius_world: 6.0,
        color_srgb: [0.05, 0.2, 1.0],
        pick_id: 1,
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[occluder],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px_hyb = target.read_rgba8(gpu).unwrap();
    assert!(px_hyb[idx + 2] > 150 && px_hyb[idx] < 60);

    let pass = RgbaToNv12Pass::new(gpu);
    let (sw_w, sw_h) = (32u32, 16u32);
    let swatches: [[u8; 3]; 8] = [
        [0, 0, 0],
        [255, 255, 255],
        [8, 12, 6],
        [220, 40, 30],
        [30, 210, 45],
        [40, 60, 230],
        [180, 140, 20],
        [0, 255, 0],
    ];
    let mut left_rgba = vec![0u8; (sw_w * sw_h * 4) as usize];
    let mut right_rgba = vec![0u8; (sw_w * sw_h * 4) as usize];
    for y in 0..sw_h {
        for x in 0..sw_w {
            let i = ((y * sw_w + x) * 4) as usize;
            let sw = swatches[((x / 4) as usize).min(7)];
            left_rgba[i..i + 4].copy_from_slice(&[sw[0], sw[1], sw[2], 255]);
            let rc = if x < 16 {
                [255, 0, 0, 255]
            } else {
                [12, 8, 16, 255]
            };
            right_rgba[i..i + 4].copy_from_slice(&rc);
        }
    }
    let upload_tex = |rgba: &[u8]| {
        let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: sw_w,
                height: sw_h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            tex.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(sw_w * 4),
                rows_per_image: Some(sw_h),
            },
            wgpu::Extent3d {
                width: sw_w,
                height: sw_h,
                depth_or_array_layers: 1,
            },
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        (tex, view)
    };
    let (_lt, lv) = upload_tex(&left_rgba);
    let (_rt, rv) = upload_tex(&right_rgba);
    let nv12 = pass
        .convert_stereo_sbs_blocking(gpu, &lv, &rv, sw_w, sw_h)
        .unwrap();
    let (tw, th) = ((sw_w * 2) as usize, sw_h as usize);
    let decode = |x: usize, y: usize| -> [u8; 3] {
        let yf = f64::from(nv12[y * tw + x]) / 255.0;
        let uv_off = tw * th + (y / 2) * tw + (x / 2) * 2;
        let cb = (f64::from(nv12[uv_off]) - 128.0) / 255.0;
        let cr = (f64::from(nv12[uv_off + 1]) - 128.0) / 255.0;
        [
            ((yf + 1.5748 * cr).clamp(0.0, 1.0) * 255.0).round() as u8,
            ((yf - 0.18732427 * cb - 0.46812427 * cr).clamp(0.0, 1.0) * 255.0).round() as u8,
            ((yf + 1.8556 * cb).clamp(0.0, 1.0) * 255.0).round() as u8,
        ]
    };
    for (i, expected) in swatches.iter().enumerate() {
        let got = decode(i * 4 + 1, 5);
        for c in 0..3 {
            assert!(got[c].abs_diff(expected[c]) <= 2);
        }
    }
    assert_eq!((nv12[0], nv12[4]), (0, 255));
    let left_edge = decode(31, 8);
    let right_edge = decode(32, 8);
    assert!(left_edge[1] > 250 && left_edge[0] <= 2 && right_edge[0] > 250 && right_edge[1] <= 2);
}

#[test]
fn passthrough_premultiplied_alpha_r8_pack_and_half_space_clip_plane_picking() {
    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let (pkg, raw_brick) = build_sphere_pkg(
        dir.path(),
        "passthrough_clip",
        DVec3::splat(32.0),
        18.0,
        50000,
        false,
    );
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let mut renderer = VolumeRenderer::new(gpu, IntensityType::U16, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut renderer);

    let target = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    let view = CameraView {
        eye_world: DVec3::new(32.0, 32.0, 120.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45f64.to_radians(),
        },
        viewport: [64, 64],
        near: 0.5,
        far: 500.0,
    };
    let pt_params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        passthrough_alpha: true,
        ..Default::default()
    };
    let base_app = ChannelAppearance {
        visible: true,
        mode: RenderMode::Mip,
        colormap: Colormap::Tint,
        color: [0.0, 1.0, 0.2],
        window_low: 0.0,
        window_high: 65535.0,
        gamma: 1.0,
        opacity: 1.0,
        dvr_density: 0.04,
        iso_low: 30000.0,
        iso_high: 65535.0,
        invert: false,
    };
    let c_idx = (32 * 64 + 32) * 4;

    renderer.update_channels(gpu, &[base_app], IntensityType::U16);
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &pt_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let mip_px = target.read_rgba8(gpu).unwrap();
    assert!(mip_px[c_idx + 1] > 180 && mip_px[c_idx + 3] == 0 && mip_px[0..4] == [0, 0, 0, 0]);

    renderer.update_channels(
        gpu,
        &[ChannelAppearance {
            mode: RenderMode::Dvr,
            ..base_app
        }],
        IntensityType::U16,
    );
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &pt_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let dvr_px = target.read_rgba8(gpu).unwrap();
    assert!(dvr_px[c_idx + 3] > 20 && dvr_px[c_idx + 3] < 250 && dvr_px[0..4] == [0, 0, 0, 0]);

    let iso_app = ChannelAppearance {
        mode: RenderMode::Iso,
        color: [1.0, 1.0, 1.0],
        ..base_app
    };
    renderer.update_channels(gpu, &[iso_app], IntensityType::U16);
    let hover = HoverAid {
        world_pos: DVec3::new(10.0, 56.0, 32.0),
        radius_world: 6.0,
        color_srgb: [1.0, 0.9, 0.2],
        tangent_normal: None,
    };
    renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 1,
            params: &pt_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: Some(&hover),
        },
        &target,
    );
    let iso_px = target.read_rgba8(gpu).unwrap();
    assert_eq!(iso_px[c_idx + 3], 255);
    assert!(iso_px.as_chunks::<4>().0.iter().enumerate().any(|(i, p)| {
        let (x, y) = (i % 64, i / 64);
        x < 24 && y < 24 && p[3] >= 200 && p[0] > 150
    }));

    let r8 = R8AlphaPackPass::new(gpu)
        .pack_stereo_sbs_blocking(gpu, target.color_view(), target.color_view(), [64, 64])
        .unwrap();
    assert_eq!(r8.len(), 128 * 64);
    assert_eq!((r8[32 * 128 + 32], r8[32 * 128 + 96], r8[0]), (255, 255, 0));

    let cut_n = DVec3::new(0.6, 0.0, -0.8).normalize();
    let clip_plane = [cut_n.x, cut_n.y, cut_n.z, -cut_n.dot(DVec3::splat(32.0))];
    let light_dir = -cut_n;
    let clip_params = VolumeRenderParams {
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        clip_plane: Some(clip_plane),
        lighting: LightingParams {
            direction_view: [light_dir.x as f32, light_dir.y as f32, light_dir.z as f32],
            ambient: 0.2,
            diffuse: 0.8,
            specular: 0.0,
            tied_to_camera: false,
            world_direction_override: None,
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
            params: &clip_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &target,
    );
    let px = target.read_rgba8(gpu).unwrap();
    let center_r = px[(32 * 64 + 32) * 4];
    let near_r = px[(32 * 64 + 34) * 4];
    assert!(center_r > 235 && center_r.abs_diff(near_r) <= 4);

    let pick = pick_volume_ray_cached(
        manifest,
        &VolumePickQuery {
            view: &view,
            pixel: [32.0, 32.0],
            timepoint: 0,
            lod: 0,
            filtering: Filtering::Trilinear,
            clip: &ClipBounds::default(),
            clip_plane: Some(clip_plane),
            appearances: &[iso_app],
            pick_labels: false,
            section_planes: &[],
        },
        |_t, _c, _l, xyz| {
            let idx =
                ((xyz[2] + 1) as usize * 66 + (xyz[1] + 1) as usize) * 66 + (xyz[0] + 1) as usize;
            Some(f32::from(raw_brick[idx]))
        },
        |_| 0,
    );
    assert!(pick.hit && (pick.world_pos.z - 32.0).abs() < 1.5);
    assert!((pick.surface_normal.unwrap() - (-cut_n)).length() < 1e-3);
}

#[test]
fn direct_brick_dir_nonzero_origin_and_focus_box_wireframe_match_oracle() {
    use m4d_format::BrickKey;
    use m4d_render::{ENTRY_RESIDENT, PageTableEntry};
    use m4d_testkit::packages::build_4d_2lod_multibrick_pkg;

    let gpu = shared_gpu();
    let dir = tempdir().unwrap();
    let pkg = build_4d_2lod_multibrick_pkg(dir.path());
    let reader = PackageReader::open(&pkg).unwrap();
    let manifest = reader.manifest();

    let app = ChannelAppearance {
        visible: true,
        mode: RenderMode::Mip,
        colormap: Colormap::Tint,
        color: [1.0, 1.0, 1.0],
        window_low: 0.0,
        window_high: 255.0,
        gamma: 1.0,
        opacity: 1.0,
        dvr_density: 0.1,
        iso_low: 80.0,
        iso_high: 255.0,
        invert: false,
    };
    let hidden = ChannelAppearance {
        visible: false,
        ..app
    };

    let roi_clip = ClipBounds {
        min_norm: [0.5, 0.5, 0.5],
        max_norm: [0.75, 0.75, 1.0],
    };
    let view = CameraView {
        eye_world: DVec3::new(160.0, 160.0, 320.0),
        orientation: DQuat::IDENTITY,
        projection: Projection::Perspective {
            vertical_fov_rad: 45.0_f64.to_radians(),
        },
        viewport: [64, 64],
        near: 0.1,
        far: 1000.0,
    };
    let params = VolumeRenderParams {
        clip: roi_clip,
        show_bounding_box: false,
        show_axes: false,
        filtering: Filtering::Trilinear,
        ..Default::default()
    };

    let mut ref_renderer =
        VolumeRenderer::new(gpu, manifest.intensity_type, 64 * 1024 * 1024).unwrap();
    upload_l0_bricks(gpu, &reader, &mut ref_renderer);
    ref_renderer.update_channels(gpu, &[app, hidden], manifest.intensity_type);
    let ref_target = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    ref_renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &ref_target,
    );
    let ref_px = ref_target.read_rgba8(gpu).unwrap();

    let mut sub_renderer =
        VolumeRenderer::new(gpu, manifest.intensity_type, 32 * 1024 * 1024).unwrap();
    let key = BrickKey {
        t: 0,
        c: 0,
        lod: 0,
        bx: 2,
        by: 2,
        bz: 1,
    };
    let rec = reader.lookup_brick(key).unwrap();
    let raw = reader.read_brick_raw_bytes(key).unwrap().unwrap();
    let slot = sub_renderer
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
    sub_renderer.update_page_table(
        gpu,
        &[PageTableEntry {
            bx: 2,
            by: 2,
            bz: 1,
            channel_lod: PageTableEntry::pack_channel_lod(0, 0),
            page_slot: PageTableEntry::pack_page_slot(slot.page, slot.local_slot),
            min_max: PageTableEntry::pack_min_max(rec.min_val, rec.max_val),
            flags: ENTRY_RESIDENT,
            _pad: 0,
        }],
    );
    sub_renderer.update_channels(gpu, &[app, hidden], manifest.intensity_type);
    let sub_target = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    sub_renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &sub_target,
    );
    let sub_px = sub_target.read_rgba8(gpu).unwrap();

    let mut lit_ref = 0usize;
    let mut max_diff = 0u8;
    for (a, b) in ref_px.iter().zip(sub_px.iter()) {
        max_diff = max_diff.max(a.abs_diff(*b));
    }
    for px in ref_px.chunks_exact(4) {
        if px[0] > 10 {
            lit_ref += 1;
        }
    }
    assert!(lit_ref > 100);
    assert!(
        max_diff <= 2,
        "sub-origin direct dir differed by {max_diff}"
    );

    let box_params = VolumeRenderParams {
        focus_box: Some(ClipBounds {
            min_norm: [0.25, 0.25, 0.25],
            max_norm: [0.75, 0.75, 0.75],
        }),
        ..params
    };
    let box_target = OffscreenTarget::new_with_options(gpu, 64, 64, true, false).unwrap();
    sub_renderer.render_volume(
        gpu,
        &VolumeRenderArgs {
            manifest,
            view: &view,
            lod: 0,
            channel_count: 2,
            params: &box_params,
            extra_lines: &[],
            opaque_triangles: &[],
            track_spheres: &[],
            slice_planes_3d: &[],
            hover: None,
        },
        &box_target,
    );
    let box_px = box_target.read_rgba8(gpu).unwrap();
    let cyan_pixels = box_px
        .chunks_exact(4)
        .filter(|p| p[2] > 180 && p[1] > 160 && p[0] < 120)
        .count();
    assert!(
        cyan_pixels > 10,
        "expected cyan focus wireframe pixels, got {cyan_pixels}"
    );
}
